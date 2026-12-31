use std::collections::HashMap;
use std::sync::Arc;

use mailrs_domain::Address;
use mailrs_gmail::{GmailError, Person};
use mailrs_store::address_book;

use super::{Connected, Harness, ServedBy, harness};
use crate::contacts::{ContactBook, REFRESH_AFTER, Refreshed};
use crate::settings::Permitted;

struct Book {
    book: ContactBook<Connected>,
    _dir: tempfile::TempDir,
}

fn book(h: &Harness) -> Book {
    let dir = tempfile::tempdir().unwrap();
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    Book {
        book: ContactBook::new(
            Arc::new(Connected(connected)),
            h.db.clone(),
            dir.path().join("photos"),
        ),
        _dir: dir,
    }
}

fn person(resource: &str, name: &str, emails: &[&str], photo: Option<&str>) -> Person {
    Person {
        details: Default::default(),
        resource: resource.into(),
        name: Some(name.into()),
        emails: emails.iter().map(|e| e.to_string()).collect(),
        photo_url: photo.map(str::to_string),
        organization: Some("Fernwood".into()),
        phone: None,
    }
}

#[tokio::test]
async fn a_refresh_walks_every_page_and_downloads_each_photo_once() {
    let h = harness().await;
    let b = book(&h);
    // The fake pages two at a time, so four contacts take two calls.
    h.fake.with(|s| {
        s.contacts = vec![
            person(
                "people/c1",
                "Mara Okafor",
                &["mara@example.org"],
                Some("p/mara"),
            ),
            person("people/c2", "Theo Lang", &["theo@example.org"], None),
            person(
                "people/c3",
                "Priya Raman",
                &["priya@fernwood.example"],
                None,
            ),
            person(
                "people/c4",
                "Jonas Weber",
                &["jonas@fernwood.example"],
                None,
            ),
        ];
        s.photos.insert("p/mara".into(), b"jpeg".to_vec());
    });

    let refreshed = b.book.refresh(h.account_id).await.unwrap();
    assert_eq!(
        refreshed,
        Permitted::Done(Refreshed {
            contacts: 4,
            photos: 1,
            ..Refreshed::default()
        })
    );
    let mara = b.book.card("MARA@example.org").await.unwrap().unwrap();
    assert_eq!(mara.contact.name.as_deref(), Some("Mara Okafor"));
    assert_eq!(mara.contact.organization.as_deref(), Some("Fernwood"));
    let photo = mara.photo.expect("the photo landed on disk");
    assert_eq!(std::fs::read(&photo).unwrap(), b"jpeg");

    // The second refresh hands back the sync token, which asks for
    // changes alone, and touches no photo.
    let again = b.book.refresh(h.account_id).await.unwrap();
    assert_eq!(
        again,
        Permitted::Done(Refreshed {
            contacts: 0,
            photos: 0,
            ..Refreshed::default()
        })
    );
    assert_eq!(
        h.fake.with(|s| s.usage.calls_to("people.connections.list")),
        3,
        "two pages, then one call with the sync token"
    );
    assert_eq!(std::fs::read(&photo).unwrap(), b"jpeg");
}

#[tokio::test]
async fn a_photo_whose_file_went_is_downloaded_again() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara",
            &["mara@example.org"],
            Some("p/mara"),
        )];
        s.photos.insert("p/mara".into(), b"jpeg".to_vec());
    });
    b.book.refresh(h.account_id).await.unwrap();
    let card = b.book.card("mara@example.org").await.unwrap().unwrap();
    let photo = card.photo.expect("on disk");
    std::fs::remove_file(&photo).unwrap();

    b.book.refresh(h.account_id).await.unwrap();

    assert_eq!(std::fs::read(&photo).unwrap(), b"jpeg");
}

#[tokio::test]
async fn an_empty_photo_is_recorded_as_none_and_not_asked_again() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara",
            &["mara@example.com"],
            Some("p/empty"),
        )];
        s.photos.insert("p/empty".into(), Vec::new());
    });
    b.book.refresh(h.account_id).await.unwrap();
    let account_id = h.account_id;
    let missing =
        h.db.read(move |c| address_book::missing_photos(c, account_id))
            .await
            .unwrap();
    assert!(
        missing.is_empty(),
        "the empty photo is recorded, so no refresh asks again"
    );
}

#[tokio::test]
async fn contacts_wait_for_the_permission() {
    let h = harness().await;
    let b = book(&h);
    h.fake.fail_next(GmailError::MissingScope);
    assert_eq!(
        b.book.refresh(h.account_id).await.unwrap(),
        Permitted::NeedsPermission
    );
}

/// One account without the permission used to stop the refresh, so every
/// account after it went unread. The harness has one account, so it goes
/// in twice, and Google refuses only the first read.
#[tokio::test]
async fn an_account_without_the_permission_does_not_hold_up_the_rest() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara Okafor",
            &["mara@example.org"],
            None,
        )]
    });
    h.fake.fail_next(GmailError::MissingScope);
    let read = b
        .book
        .refresh_stale(&[h.account_id, h.account_id], crate::now_millis())
        .await
        .unwrap();
    assert_eq!(read.needs_permission, vec![h.account_id]);
    assert_eq!(read.contacts, 1);
}

#[tokio::test]
async fn an_account_that_fails_does_not_hold_up_the_rest() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara Okafor",
            &["mara@example.org"],
            None,
        )]
    });
    h.fake.fail_next(GmailError::ApiDisabled {
        service: "People API".into(),
        enable_url: "https://console.example/enable".into(),
    });
    let read = b
        .book
        .refresh_stale(&[h.account_id, h.account_id], crate::now_millis())
        .await
        .unwrap();
    assert_eq!(read.contacts, 1);
    assert_eq!(read.failed, vec![h.account_id]);
    assert_eq!(
        read.api_off,
        Some(("People API".into(), "https://console.example/enable".into()))
    );
}

#[tokio::test]
async fn an_expired_sync_token_reads_the_whole_address_book_again() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara Okafor",
            &["mara@example.org"],
            None,
        )]
    });
    b.book.refresh(h.account_id).await.unwrap();

    h.fake.fail_next(GmailError::ExpiredSyncToken);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c9",
            "Theo Lang",
            &["theo@example.org"],
            None,
        )]
    });
    let refreshed = b.book.refresh(h.account_id).await.unwrap();
    assert_eq!(
        refreshed,
        Permitted::Done(Refreshed {
            contacts: 1,
            photos: 0,
            ..Refreshed::default()
        })
    );
    // Reading it all again replaces what the stale token would have kept.
    assert!(b.book.card("mara@example.org").await.unwrap().is_none());
    assert!(b.book.card("theo@example.org").await.unwrap().is_some());
}

/// Reading the whole address book again after the token expired can fail
/// part way. The book keeps what it held rather than the pages that made
/// it through.
#[tokio::test]
async fn a_read_again_that_fails_part_way_keeps_the_address_book() {
    let h = harness().await;
    let b = book(&h);
    let three = vec![
        person("people/c1", "Mara Okafor", &["mara@example.org"], None),
        person("people/c2", "Theo Lang", &["theo@example.org"], None),
        person("people/c3", "Priya Raman", &["priya@example.org"], None),
    ];
    h.fake.with(|s| s.contacts = three);
    b.book.refresh(h.account_id).await.unwrap();

    // The stored token has expired; the first page of the new read comes
    // back and the second fails.
    h.fake.fail_next(GmailError::ExpiredSyncToken);
    let mut expired = h.fake.hold("people.connections.list");
    let refreshing = b.book.refresh(h.account_id);
    let failing = async {
        expired.entered().await;
        let mut first = h.fake.hold("people.connections.list");
        expired.release();
        first.entered().await;
        let mut second = h.fake.hold("people.connections.list");
        first.release();
        second.entered().await;
        h.fake.fail_next(GmailError::Network("down".into()));
        second.release();
    };
    let (refreshed, ()) = tokio::join!(refreshing, failing);

    assert!(refreshed.is_err(), "{refreshed:?}");
    for email in ["mara@example.org", "theo@example.org", "priya@example.org"] {
        assert!(
            b.book.card(email).await.unwrap().is_some(),
            "{email} is still in the book"
        );
    }
}

#[tokio::test]
async fn a_fresh_address_book_is_left_alone() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara Okafor",
            &["mara@example.org"],
            None,
        )]
    });
    b.book.refresh(h.account_id).await.unwrap();
    let calls = h.fake.with(|s| s.usage.calls_to("people.connections.list"));

    let now = crate::now_millis();
    b.book.refresh_stale(&[h.account_id], now).await.unwrap();
    assert_eq!(
        h.fake.with(|s| s.usage.calls_to("people.connections.list")),
        calls,
        "a book read minutes ago is not read again"
    );

    b.book
        .refresh_stale(&[h.account_id], now + REFRESH_AFTER + 1)
        .await
        .unwrap();
    assert!(h.fake.with(|s| s.usage.calls_to("people.connections.list")) > calls);
}

#[tokio::test]
async fn turning_contacts_off_leaves_nothing_behind() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara Okafor",
            &["mara@example.org"],
            Some("p/mara"),
        )];
        s.photos.insert("p/mara".into(), b"jpeg".to_vec());
    });
    b.book.refresh(h.account_id).await.unwrap();
    let photo = b
        .book
        .card("mara@example.org")
        .await
        .unwrap()
        .unwrap()
        .photo
        .unwrap();

    b.book.forget(h.account_id).await.unwrap();
    assert!(!photo.exists());
    assert!(b.book.card("mara@example.org").await.unwrap().is_none());
    let left = h.db.read(address_book::list).await.unwrap();
    assert!(left.is_empty());
}

fn to(name: Option<&str>, email: &str) -> Address {
    Address {
        name: name.map(str::to_string),
        email: email.into(),
    }
}

fn emails(people: &[Address]) -> Vec<&str> {
    people.iter().map(|a| a.email.as_str()).collect()
}

#[tokio::test]
async fn a_recipient_already_in_the_sending_accounts_address_book_is_not_new() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        s.contacts = vec![person(
            "people/c1",
            "Mara Okafor",
            &["mara@example.org"],
            None,
        )];
    });
    b.book.refresh(h.account_id).await.unwrap();

    let new = b
        .book
        .new_recipients(
            h.account_id,
            &[
                to(Some("Mara"), "MARA@example.org"),
                to(Some("Ana Lima"), "ana@example.pt"),
                to(None, "ana@example.pt"),
                to(None, "me@example.com"),
                to(None, "no-reply@shop.example"),
                to(None, "not an address"),
            ],
        )
        .await
        .unwrap();
    assert_eq!(emails(&new), ["ana@example.pt"]);
    assert_eq!(new[0].name.as_deref(), Some("Ana Lima"));
}

#[tokio::test]
async fn an_account_without_contacts_is_offered_nobody() {
    let h = harness().await;
    let mut services = crate::AccountServices::google(Arc::clone(&h.fake));
    services.contacts = None;
    let dir = tempfile::tempdir().unwrap();
    let book = ContactBook::new(
        Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services)),
        h.db.clone(),
        dir.path().join("photos"),
    );
    let new = book
        .new_recipients(h.account_id, &[to(Some("Ana Lima"), "ana@example.pt")])
        .await
        .unwrap();
    assert!(new.is_empty());
}

#[tokio::test]
async fn a_declined_offer_is_not_made_again_for_that_account() {
    let h = harness().await;
    let b = book(&h);
    b.book
        .decline_recipients(h.account_id, &["Ana@example.pt".into()])
        .await
        .unwrap();
    let new = b
        .book
        .new_recipients(
            h.account_id,
            &[to(None, "ana@example.pt"), to(None, "rui@example.pt")],
        )
        .await
        .unwrap();
    assert_eq!(emails(&new), ["rui@example.pt"]);
}

#[tokio::test]
async fn save_makes_a_contact_of_each_recipient_on_the_sending_account() {
    let h = harness().await;
    let b = book(&h);
    let saved = b
        .book
        .save_recipients(
            h.account_id,
            &[
                to(Some("Ana Lima"), "ana@example.pt"),
                to(None, "rui@example.pt"),
            ],
        )
        .await
        .unwrap();
    let Permitted::Done(saved) = saved else {
        panic!("the fake grants every scope");
    };
    assert_eq!(saved.saved.len(), 2);
    assert!(saved.failed.is_empty());
    let made: Vec<(Option<String>, Vec<String>)> = h.fake.with(|s| {
        s.contacts
            .iter()
            .map(|p| (p.name.clone(), p.emails.clone()))
            .collect()
    });
    assert_eq!(
        made,
        [
            (Some("Ana Lima".into()), vec!["ana@example.pt".into()]),
            (None, vec!["rui@example.pt".into()]),
        ]
    );
    // The address book on this computer has them at once, and neither is
    // offered again.
    let account_id = h.account_id;
    let held =
        h.db.read(move |c| address_book::holds(c, account_id, "ana@example.pt"))
            .await
            .unwrap();
    assert!(held);
    let new = b
        .book
        .new_recipients(h.account_id, &[to(None, "rui@example.pt")])
        .await
        .unwrap();
    assert!(new.is_empty());
}

#[tokio::test]
async fn save_without_the_permission_asks_for_it_and_writes_nothing() {
    let h = harness().await;
    let b = book(&h);
    h.fake.withhold(mailrs_gmail::CONTACTS_WRITE_SCOPE);
    let saved = b
        .book
        .save_recipients(h.account_id, &[to(Some("Ana Lima"), "ana@example.pt")])
        .await
        .unwrap();
    assert_eq!(saved, Permitted::NeedsPermission);
    assert!(h.fake.with(|s| s.contacts.is_empty()));
    // Nothing was answered, so the next message offers Ana again.
    let new = b
        .book
        .new_recipients(h.account_id, &[to(None, "ana@example.pt")])
        .await
        .unwrap();
    assert_eq!(emails(&new), ["ana@example.pt"]);
}

#[tokio::test]
async fn google_contacts_edit_extended_fields_and_delete_through_the_shared_book() {
    let h = harness().await;
    let b = book(&h);
    assert!(b.book.edits_details(h.account_id));
    assert_eq!(
        b.book.address_books(h.account_id).await.unwrap()[0].0,
        "people/me"
    );
    let fields = mailrs_gmail::ContactFields {
        name: Some("Demo Contact".into()),
        phones: Some(vec!["+1 202 555 0101".into(), "+1 202 555 0102".into()]),
        details: mailrs_domain::contact::Changes {
            birthday: Some("--04-23".into()),
            notes: Some("Demo notes".into()),
            groups: Some(vec!["Friends".into()]),
            ..Default::default()
        },
        ..Default::default()
    };
    let Permitted::Done(made) = b.book.create(h.account_id, &fields, true).await.unwrap() else {
        panic!("permission")
    };
    assert_eq!(made.details.phones.len(), 2);
    assert_eq!(made.details.groups, ["Friends"]);
    assert_eq!(made.details.birthday, "--04-23");
    b.book
        .delete(h.account_id, made.resource, None)
        .await
        .unwrap();
    assert!(h.db.read(address_book::list).await.unwrap().is_empty());
}

#[tokio::test]
async fn resetting_a_cursor_replaces_cached_groups_and_keeps_the_photo() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        let mut old = person("people/c1", "Demo", &["demo@example.org"], Some("p/demo"));
        old.details.groups = vec!["Friends,Work".into()];
        old.details.birthday = "19850423".into();
        s.contacts = vec![old];
        s.photos.insert("p/demo".into(), b"jpeg".to_vec());
    });
    b.book.refresh(h.account_id).await.unwrap();
    let old = b.book.card("demo@example.org").await.unwrap().unwrap();
    assert_eq!(old.contact.details.groups, ["Friends,Work"]);
    let account = h.account_id;
    h.db.write(move |c| address_book::set_book(c, account, None, 0))
        .await
        .unwrap();
    h.fake.with(|s| {
        s.contacts[0].details.groups = vec!["Friends".into(), "Work".into()];
        s.contacts[0].details.birthday = "1985-04-23".into();
    });
    b.book.refresh(h.account_id).await.unwrap();
    let updated = b.book.card("demo@example.org").await.unwrap().unwrap();
    assert_eq!(updated.contact.details.groups, ["Friends", "Work"]);
    assert_eq!(updated.contact.details.birthday, "1985-04-23");
    assert_eq!(updated.photo, old.photo);
    assert_eq!(std::fs::read(updated.photo.unwrap()).unwrap(), b"jpeg");
}

#[tokio::test]
async fn a_full_refresh_forgets_a_group_card_the_server_no_longer_holds() {
    let h = harness().await;
    let b = book(&h);
    h.fake.with(|s| {
        let mut group = person("people/g1", "Friends", &[], None);
        group.details.members = Some(vec!["demo".into()]);
        s.contacts = vec![
            person("people/c1", "Demo", &["demo@example.org"], None),
            group,
        ];
    });
    b.book.refresh(h.account_id).await.unwrap();
    let rows = || {
        h.db.read(|c| Ok(c.query_row("SELECT count(*) FROM contacts", [], |r| r.get::<_, i64>(0))?))
    };
    assert_eq!(rows().await.unwrap(), 2);
    let account = h.account_id;
    h.db.write(move |c| address_book::set_book(c, account, None, 0))
        .await
        .unwrap();
    h.fake
        .with(|s| s.contacts.retain(|p| p.resource != "people/g1"));
    b.book.refresh(h.account_id).await.unwrap();
    assert_eq!(rows().await.unwrap(), 1);
}
