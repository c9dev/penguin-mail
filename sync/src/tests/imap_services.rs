//! An IMAP account's services, as connect_imap builds them from the found
//! servers, and the local copy, the address book and the settings over
//! them.

use std::sync::Arc;

use mailrs_dav::Kind;
use mailrs_dav::fake::FakeDav;
use mailrs_domain::Filter;
use mailrs_sieve::fake::FakeSieve;
use mailrs_store::services::{self, FoundService, ServiceKind};

use crate::calendar_copy::CalendarCopy;
use crate::passwords::{MemoryPasswords, PasswordStore};
use crate::services::{CalDav, CardDav, SieveRules};
use crate::tests::{ServedBy, imap_harness};
use crate::{
    AccountSettings, AnyAutoReply, AnyCalendar, AnyContacts, AnyDav, AnyRules, AnySieve,
    ContactBook, ContactsService, Permitted, Replaced, RulesPlace, connect_imap,
};

fn found(kind: ServiceKind, url: &str, confirmed: bool) -> FoundService {
    FoundService {
        kind,
        url: url.into(),
        user_name: "me@example.com".into(),
        confirmed,
        source: "table".into(),
    }
}

/// An IMAP account saved with servers and a password, as sign-in leaves it.
async fn saved(
    rows: Vec<FoundService>,
) -> (
    mailrs_store::Db,
    mailrs_domain::Account,
    Arc<MemoryPasswords>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
    let account = db
        .write(move |c| {
            let id =
                mailrs_store::accounts::insert_imap_account(c, "me@example.com", "Example", 0)?
                    .expect("a new account");
            let tls = |host: &str, port| mailrs_discover::Server {
                host: host.into(),
                port,
                security: mailrs_discover::Security::Tls,
                user_name: mailrs_discover::UserName::Address,
            };
            mailrs_store::servers::save(
                c,
                id,
                &crate::servers_for(
                    &tls("imap.example.com", 993),
                    "me@example.com",
                    &tls("smtp.example.com", 465),
                    "me@example.com",
                ),
            )?;
            for row in &rows {
                services::save(c, id, row)?;
            }
            Ok(mailrs_store::accounts::account(c, id)?.expect("just made"))
        })
        .await
        .unwrap();
    let passwords = Arc::new(MemoryPasswords::default());
    passwords.save(account.id, "pw").unwrap();
    (db, account, passwords, dir)
}

#[tokio::test]
async fn an_account_with_no_servers_found_keeps_rules_here_and_has_no_reply() {
    let (db, account, passwords, _dir) = saved(Vec::new()).await;
    let services = connect_imap(&db, passwords, &account, 30).await.unwrap();
    assert!(matches!(services.rules, Some(AnyRules::Local(_))));
    assert_eq!(
        services.rules.as_ref().map(AnyRules::place),
        Some(RulesPlace::ThisComputer)
    );
    assert!(services.auto_reply.is_none() && services.calendar.is_none());
    assert!(
        matches!(services.contacts, Some(crate::AnyContacts::Local(_))),
        "with no server, the address book stays on this computer"
    );
    let offers = services.offers();
    assert!(offers.rules && offers.contacts && !offers.auto_reply && !offers.calendar);
}

#[tokio::test]
async fn confirmed_servers_serve_the_calendar_contacts_rules_and_reply() {
    let rows = vec![
        found(ServiceKind::CalDav, "https://caldav.example.com/", true),
        found(ServiceKind::CardDav, "https://carddav.example.com/", true),
        found(ServiceKind::Sieve, "imap.example.com:4190", true),
    ];
    let (db, account, passwords, _dir) = saved(rows).await;
    let services = connect_imap(&db, passwords, &account, 30).await.unwrap();
    assert!(matches!(services.calendar, Some(AnyCalendar::Dav(_))));
    assert!(matches!(services.contacts, Some(AnyContacts::Dav(_))));
    assert!(matches!(services.rules, Some(AnyRules::Sieve(_))));
    assert!(matches!(services.auto_reply, Some(AnyAutoReply::Sieve(_))));
    assert_eq!(
        services.rules.as_ref().map(AnyRules::place),
        Some(RulesPlace::Server)
    );
    let offers = services.offers();
    assert!(
        offers.calendar && !offers.event_files && !offers.moves_events && !offers.calendar_list
    );
}

#[tokio::test]
async fn a_server_nobody_confirmed_is_not_used() {
    let (db, account, passwords, _dir) = saved(vec![found(
        ServiceKind::CalDav,
        "https://dav.elsewhere.example/",
        false,
    )])
    .await;
    let services = connect_imap(&db, passwords, &account, 30).await.unwrap();
    assert!(
        services.calendar.is_none(),
        "the password never goes to a host the person did not say yes to"
    );
}

#[tokio::test]
async fn the_local_copy_reads_a_caldav_calendar_and_sends_an_edit_back() {
    let h = imap_harness().await;
    let dav = Arc::new(FakeDav::new());
    dav.add_collection("/cal/work/", Kind::Calendar, "Work", None);
    dav.put_resource(
        "/cal/work/lunch.ics",
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t//EN\r\nBEGIN:VEVENT\r\nUID:lunch\r\nDTSTART:20261006T120000Z\r\n\
         DTEND:20261006T130000Z\r\nSUMMARY:Lunch\r\nX-KEEP:yes\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let mail = h.sync.services().mail.clone();
    let services = h
        .sync
        .services()
        .clone()
        .with_calendar(AnyCalendar::Dav(CalDav::new(
            Arc::new(AnyDav::from(Arc::clone(&dav))),
            mail,
            vec!["me@example.com".into()],
        )));
    let accounts = Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services));
    let copy = CalendarCopy::new(accounts, h.db.clone());
    copy.refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    let account_id = h.account_id;
    let stored =
        h.db.read(move |c| mailrs_store::calendar::find_event(c, account_id, "lunch"))
            .await
            .unwrap()
            .expect("read into the copy");
    assert_eq!(stored.title, "Lunch");
    copy.save(
        h.account_id,
        mailrs_domain::calendar::Event {
            title: "Lunch, moved".into(),
            ..stored
        },
    )
    .await
    .unwrap();
    copy.send(h.account_id).await.unwrap();
    let body = dav.body("/cal/work/lunch.ics").unwrap();
    assert!(
        body.contains("SUMMARY:Lunch\\, moved") && body.contains("X-KEEP:yes"),
        "{body}"
    );
}

#[tokio::test]
async fn a_lost_token_reads_the_calendar_whole_once_and_doubles_nothing() {
    let h = imap_harness().await;
    let dav = Arc::new(FakeDav::new());
    dav.add_collection("/cal/work/", Kind::Calendar, "Work", None);
    dav.put_resource(
        "/cal/work/a.ics",
        "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261006T120000Z\r\nDTEND:20261006T130000Z\r\nSUMMARY:A\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
    );
    let mail = h.sync.services().mail.clone();
    let services = h
        .sync
        .services()
        .clone()
        .with_calendar(AnyCalendar::Dav(CalDav::new(
            Arc::new(AnyDav::from(Arc::clone(&dav))),
            mail,
            vec![],
        )));
    let copy = CalendarCopy::new(
        Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services)),
        h.db.clone(),
    );
    let now = crate::now_millis();
    copy.refresh(h.account_id, now).await.unwrap();
    dav.remove_resource("/cal/work/a.ics");
    dav.forget_tokens();
    copy.permission_changed(h.account_id);
    copy.refresh(h.account_id, now + 120_000).await.unwrap();
    let account_id = h.account_id;
    assert!(
        h.db.read(move |c| mailrs_store::calendar::find_event(c, account_id, "a"))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn an_address_book_that_came_reads_the_contacts_whole() {
    let h = imap_harness().await;
    let dav = Arc::new(FakeDav::new());
    dav.add_collection("/card/default/", Kind::AddressBook, "Contacts", None);
    dav.put_resource(
        "/card/default/a.vcf",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ana\r\nEMAIL:ana@example.pt\r\nEND:VCARD\r\n",
    );
    let services = h
        .sync
        .services()
        .clone()
        .with_contacts(AnyContacts::Dav(CardDav::new(Arc::new(AnyDav::from(
            Arc::clone(&dav),
        )))));
    let accounts = Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services));
    let photos = tempfile::tempdir().unwrap();
    let book = ContactBook::new(accounts, h.db.clone(), photos.path().to_path_buf());
    book.refresh(h.account_id).await.unwrap();
    dav.add_collection("/card/work/", Kind::AddressBook, "Work", None);
    dav.put_resource(
        "/card/work/b.vcf",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Bruno\r\nEMAIL:bruno@example.org\r\nEND:VCARD\r\n",
    );
    let Permitted::Done(refreshed) = book.refresh(h.account_id).await.unwrap() else {
        panic!("the contacts were refused");
    };
    assert_eq!(refreshed.contacts, 2);
}

#[tokio::test]
async fn the_settings_ask_before_replacing_a_script_and_go_ahead_after_a_yes() {
    let h = imap_harness().await;
    let sieve = Arc::new(FakeSieve::new("fileinto vacation imap4flags"));
    sieve.put_elsewhere("mine", "keep;\n", true);
    let imap = h.sync.services().mail.clone();
    let rules = SieveRules::new(
        Arc::new(AnySieve::from(Arc::clone(&sieve))),
        imap,
        "me@example.com".into(),
        "Example".into(),
    );
    let services = h
        .sync
        .services()
        .clone()
        .with_rules(AnyRules::Sieve(rules.clone()))
        .with_auto_reply(AnyAutoReply::Sieve(rules));
    let settings = AccountSettings::new(
        Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services)),
        h.db.clone(),
    );
    let refused = settings
        .add_rule(h.account_id, Filter::block("pest@example.com"))
        .await
        .unwrap_err();
    assert!(matches!(
        refused,
        crate::SyncError::Backend(crate::BackendError::WouldReplace { .. })
    ));
    settings.take_over_rules(h.account_id).await.unwrap();
    assert!(matches!(
        settings
            .add_rule(h.account_id, Filter::block("pest@example.com"))
            .await
            .unwrap(),
        Permitted::Done(_)
    ));
}

#[tokio::test]
async fn an_edit_through_the_settings_keeps_its_place_on_a_sieve_server() {
    let h = imap_harness().await;
    let sieve = Arc::new(FakeSieve::new("fileinto vacation imap4flags"));
    let imap = h.sync.services().mail.clone();
    let rules = SieveRules::new(
        Arc::new(AnySieve::from(Arc::clone(&sieve))),
        imap,
        "me@example.com".into(),
        "Example".into(),
    );
    let services = h.sync.services().clone().with_rules(AnyRules::Sieve(rules));
    let settings = AccountSettings::new(
        Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services)),
        h.db.clone(),
    );
    let Permitted::Done(first) = settings
        .add_rule(h.account_id, Filter::block("a@example.com"))
        .await
        .unwrap()
    else {
        panic!("refused")
    };
    settings
        .add_rule(h.account_id, Filter::block("b@example.com"))
        .await
        .unwrap();
    let puts = sieve.puts();
    let Permitted::Done(Replaced::Swapped(_)) = settings
        .replace_rule(h.account_id, &first, Filter::block("c@example.com"))
        .await
        .unwrap()
    else {
        panic!("not swapped")
    };
    assert_eq!(
        sieve.puts(),
        puts + 1,
        "one script write, not a create and a delete"
    );
    let Permitted::Done(all) = settings.rules(h.account_id).await.unwrap() else {
        panic!("refused")
    };
    assert_eq!(all.len(), 2);
    assert!(format!("{:?}", all[0]).contains("c@example.com"), "{all:?}");
}

#[tokio::test]
async fn a_contacts_server_that_refuses_the_login_says_so() {
    let dav = Arc::new(FakeDav::new());
    dav.refuse_login(true);
    let contacts = AnyContacts::Dav(CardDav::new(Arc::new(AnyDav::from(Arc::clone(&dav)))));
    assert!(contacts.login_refused().is_none());
    let _ = contacts.connections(None, None).await;
    assert!(contacts.login_refused().is_some());
}

#[tokio::test]
async fn an_edit_through_the_settings_keeps_its_place_among_local_rules() {
    let h = imap_harness().await;
    let rules = AnyRules::Local(crate::LocalRules::new(h.db.clone(), h.account_id));
    let services = h.sync.services().clone().with_rules(rules);
    let settings = AccountSettings::new(
        Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services)),
        h.db.clone(),
    );
    let Permitted::Done(first) = settings
        .add_rule(h.account_id, Filter::block("a@example.com"))
        .await
        .unwrap()
    else {
        panic!("refused")
    };
    settings
        .add_rule(h.account_id, Filter::block("b@example.com"))
        .await
        .unwrap();
    settings
        .replace_rule(h.account_id, &first, Filter::block("c@example.com"))
        .await
        .unwrap();
    let Permitted::Done(all) = settings.rules(h.account_id).await.unwrap() else {
        panic!("refused")
    };
    assert_eq!(all.len(), 2);
    assert!(format!("{:?}", all[0]).contains("c@example.com"), "{all:?}");
}

#[tokio::test]
async fn a_caldav_account_offers_quiet_changes() {
    let h = imap_harness().await;
    let dav = Arc::new(FakeDav::new());
    let mail = h.sync.services().mail.clone();
    let services = h
        .sync
        .services()
        .clone()
        .with_calendar(AnyCalendar::Dav(CalDav::new(
            Arc::new(AnyDav::from(dav)),
            mail,
            vec!["me@example.com".into()],
        )));
    assert!(services.offers().quiet_changes);
}

/// A Fastmail invitation to one Tuesday of a weekly meeting carries no
/// rule of its own. The copy holds the series' resource, rule and all, so
/// the card's series line comes from there.
#[tokio::test]
async fn a_caldav_invitation_to_one_occurrence_says_how_its_series_runs() {
    use chrono::{Datelike, Duration, Utc, Weekday};
    let h = imap_harness().await;
    let mut first = Utc::now().date_naive() + Duration::days(1);
    while first.weekday() != Weekday::Tue {
        first = first.succ_opt().unwrap();
    }
    let stamp = |day: chrono::NaiveDate| day.format("%Y%m%dT090000Z").to_string();
    let dav = Arc::new(FakeDav::new());
    dav.add_collection("/cal/work/", Kind::Calendar, "Work", None);
    dav.put_resource(
        "/cal/work/standup.ics",
        &format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//t//EN\r\nBEGIN:VEVENT\r\nUID:standup@fastmail\r\n\
             DTSTART:{start}\r\nDTEND:{end}\r\nRRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=10\r\nSUMMARY:Stand-up\r\n\
             ORGANIZER:mailto:boss@example.com\r\nATTENDEE;PARTSTAT=NEEDS-ACTION:mailto:me@example.com\r\n\
             END:VEVENT\r\nEND:VCALENDAR\r\n",
            start = stamp(first),
            end = first.format("%Y%m%dT093000Z"),
        ),
    );
    let mail = h.sync.services().mail.clone();
    let services = h
        .sync
        .services()
        .clone()
        .with_calendar(AnyCalendar::Dav(CalDav::new(
            Arc::new(AnyDav::from(Arc::clone(&dav))),
            mail,
            vec!["me@example.com".into()],
        )));
    let accounts = Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services));
    let copy = Arc::new(CalendarCopy::new(Arc::clone(&accounts), h.db.clone()));
    copy.refresh(h.account_id, crate::now_millis())
        .await
        .unwrap();
    let invitations = crate::Invitations::new(accounts, h.db.clone(), copy);

    let fourth = first + Duration::weeks(3);
    let ics = format!(
        "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:standup@fastmail\r\nSEQUENCE:1\r\n\
         RECURRENCE-ID:{at}\r\nSUMMARY:Stand-up\r\nDTSTART:{at}\r\nDTEND:{end}\r\n\
         ORGANIZER:mailto:boss@example.com\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",
        at = stamp(fourth),
        end = fourth.format("%Y%m%dT093000Z"),
    );
    let invitation = mailrs_domain::invitation::read(&ics).expect("an invitation");
    // A moment after the fourth Tuesday starts, six are still to come.
    let now = fourth
        .and_hms_opt(9, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp_millis()
        + 1;
    assert_eq!(
        invitations
            .series(h.account_id, &invitation, now)
            .await
            .unwrap()
            .as_deref(),
        Some("Every Tuesday, 6 left")
    );
}

#[tokio::test]
async fn a_caldav_calendar_that_refuses_the_login_leaves_the_mail_accounts_state_alone() {
    let h = imap_harness().await;
    let dav = Arc::new(FakeDav::new());
    dav.refuse_login(true);
    let mail = h.sync.services().mail.clone();
    let calendar = CalDav::new(Arc::new(AnyDav::from(Arc::clone(&dav))), mail, vec![]);
    let services = h
        .sync
        .services()
        .clone()
        .with_calendar(AnyCalendar::Dav(calendar));
    let copy = CalendarCopy::new(
        Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services)),
        h.db.clone(),
    );
    copy.refresh_due(&[h.account_id], crate::now_millis(), true)
        .await
        .unwrap();
    let id = h.account_id;
    let state =
        h.db.read(move |c| mailrs_store::accounts::account(c, id))
            .await
            .unwrap()
            .unwrap()
            .state;
    assert_ne!(
        state,
        mailrs_domain::AccountState::NeedsReauth,
        "its mail still works, and its loop says how the account is"
    );
}

fn gmail_over_imap_mail(h: &crate::tests::ImapHarness) -> (crate::AnyMail, crate::AnyIdentities) {
    let services = h.sync.services();
    (services.mail.clone(), services.identities.clone())
}

fn fake_google(gmail: &Arc<crate::fake::FakeGmail>) -> crate::Google<crate::AnyGmail> {
    crate::Google::new(Arc::new(crate::AnyGmail::from(Arc::clone(gmail))))
}

#[tokio::test]
async fn gmail_over_imap_takes_local_rules_and_no_automatic_reply() {
    let h = imap_harness().await;
    let (mail, identities) = gmail_over_imap_mail(&h);
    let gmail = Arc::new(crate::fake::FakeGmail::new());
    let services = crate::AccountServices::gmail_imap(crate::GmailImapParts {
        mail,
        identities,
        rules: AnyRules::Local(crate::LocalRules::new(h.db.clone(), h.account_id)),
        google: Some(fake_google(&gmail)),
    });
    assert!(services.auto_reply.is_none());
    assert!(matches!(services.rules, Some(AnyRules::Local(_))));
    assert!(services.calendar.is_some() && services.contacts.is_some());
    assert_eq!(
        services.offers().missing(),
        vec![crate::Missing::AutoReply, crate::Missing::Categories]
    );
}

#[tokio::test]
async fn gmail_over_imap_without_a_calendar_token_has_mail_only() {
    let h = imap_harness().await;
    let (mail, identities) = gmail_over_imap_mail(&h);
    let services = crate::AccountServices::gmail_imap(crate::GmailImapParts {
        mail,
        identities,
        rules: AnyRules::Local(crate::LocalRules::new(h.db.clone(), h.account_id)),
        google: None,
    });
    assert!(services.calendar.is_none());
    assert!(services.contacts.is_none());
    assert!(services.withheld().is_empty());
}

#[tokio::test]
async fn gmail_over_imap_withholds_no_mail_scope() {
    let h = imap_harness().await;
    let (mail, identities) = gmail_over_imap_mail(&h);
    let gmail = Arc::new(crate::fake::FakeGmail::new());
    gmail.withhold(mailrs_gmail::DELETE_SCOPE);
    gmail.withhold(mailrs_gmail::SETTINGS_SCOPE);
    let google = fake_google(&gmail);
    assert!(google.withheld().settings && google.withheld().delete);
    let services = crate::AccountServices::gmail_imap(crate::GmailImapParts {
        mail,
        identities,
        rules: AnyRules::Local(crate::LocalRules::new(h.db.clone(), h.account_id)),
        google: Some(google),
    });
    assert_eq!(services.withheld(), crate::Withheld::NONE);
}

/// The calls the editor makes, on an account whose book is kept on this
/// computer: every field and a photo saved, a refresh that keeps them,
/// turning contacts off that keeps the only copy, and a delete.
#[tokio::test]
async fn a_book_on_this_computer_takes_every_edit_the_app_makes() {
    use mailrs_domain::contact::{Changes, Field};
    let h = imap_harness().await;
    let services = h.sync.services().clone().with_contacts(AnyContacts::Local(
        crate::services::LocalContacts::new(h.db.clone(), h.account_id),
    ));
    let accounts = Arc::new(ServedBy::new(h.account_id, Arc::clone(&h.sync), services));
    let photos = tempfile::tempdir().unwrap();
    let book = ContactBook::new(accounts, h.db.clone(), photos.path().to_path_buf());
    assert!(book.is_local(h.account_id));
    let made = match book
        .create(
            h.account_id,
            &mailrs_gmail::ContactFields {
                name: Some("Ana Lima".into()),
                emails: Some(vec!["ana@example.pt".into()]),
                ..Default::default()
            },
            true,
        )
        .await
        .unwrap()
    {
        Permitted::Done(made) => made,
        Permitted::NeedsPermission => panic!("a local book needs no permission"),
    };
    let every = mailrs_gmail::ContactFields {
        organization: Some("Fernwood".into()),
        phones: Some(vec!["+351 910 000 000".into()]),
        photo: Some(vec![0x89, b'P', b'N', b'G', 13, 10, 26, 10]),
        details: Changes {
            birthday: Some("--04-12".into()),
            notes: Some("Met in March".into()),
            addresses: Some(vec![[
                String::new(),
                String::new(),
                "1 Main Street".into(),
                "Lisbon".into(),
                String::new(),
                "1000-001".into(),
                "Portugal".into(),
            ]]),
            urls: Some(vec!["https://example.org".into()]),
            groups: Some(vec!["Friends".into()]),
            dates: Some(vec![Field {
                label: "Anniversary".into(),
                value: "2015-06-20".into(),
            }]),
            custom: Some(vec![Field {
                label: "Badge".into(),
                value: "42".into(),
            }]),
        },
        ..Default::default()
    };
    book.update(h.account_id, &made.resource, &every, true)
        .await
        .unwrap();
    book.refresh(h.account_id).await.unwrap();
    let stored = |db: mailrs_store::Db| async move {
        db.read(mailrs_store::address_book::list).await.unwrap()
    };
    let held = stored(h.db.clone()).await;
    let ana = held
        .iter()
        .find(|c| c.resource == made.resource)
        .expect("the refresh keeps the contact");
    let d = &ana.details;
    assert_eq!(ana.organization.as_deref(), Some("Fernwood"));
    assert_eq!(d.phones, ["+351 910 000 000"]);
    assert_eq!(d.birthday, "--04-12");
    assert_eq!(d.notes, "Met in March");
    assert_eq!(d.addresses[0][3], "Lisbon");
    assert_eq!(d.urls, ["https://example.org"]);
    assert_eq!(d.groups, ["Friends"]);
    assert_eq!(d.dates[0].value, "2015-06-20");
    assert_eq!(d.custom[0].label, "Badge");
    assert!(ana.photo_file.is_some(), "{ana:?}");

    // Turning contacts off keeps the only copy.
    book.forget(h.account_id).await.unwrap();
    assert_eq!(stored(h.db.clone()).await.len(), held.len());

    book.delete(h.account_id, made.resource.clone(), None)
        .await
        .unwrap();
    assert!(
        stored(h.db.clone())
            .await
            .iter()
            .all(|c| c.resource != made.resource)
    );
}

#[tokio::test]
async fn turning_contacts_off_keeps_a_local_book_of_an_account_that_is_not_running() {
    use mailrs_store::address_book::{self, Contact};
    let h = imap_harness().await;
    let book = ContactBook::new(
        Arc::new(crate::tests::Connected(Default::default())),
        h.db.clone(),
        tempfile::tempdir().unwrap().path().to_path_buf(),
    );
    let saved = |resource: &str| Contact {
        account_id: h.account_id,
        resource: resource.into(),
        name: Some("Ana".into()),
        ..Contact::default()
    };
    h.db.write({
        let local = saved("local/0001");
        move |c| address_book::save(c, &[local])
    })
    .await
    .unwrap();
    assert!(book.keeps_book_here(h.account_id).await.unwrap());
    book.forget(h.account_id).await.unwrap();
    assert_eq!(h.db.read(address_book::list).await.unwrap().len(), 1);
    // A server's copy of the same account is removed as before.
    h.db.write({
        let server = saved("/card/ana.vcf");
        move |c| {
            address_book::clear(c, server.account_id)?;
            address_book::save(c, &[server])
        }
    })
    .await
    .unwrap();
    assert!(!book.keeps_book_here(h.account_id).await.unwrap());
    book.forget(h.account_id).await.unwrap();
    assert!(h.db.read(address_book::list).await.unwrap().is_empty());
}

/// The mail connects and the calendar's and address book's own server shows
/// a certificate nobody accepted: the windows hear of it once, and again
/// when the server is fine.
#[tokio::test]
async fn a_refused_certificate_beside_working_mail_is_told_once() {
    use crate::certificate::{pending, waits_beside_mail};
    // Which certificates wait is kept for the whole process, so this
    // account needs an id no other test has.
    const ID: i64 = 77_010;
    let h = crate::tests::harness().await;
    h.db.write(|c| {
        let id = mailrs_store::accounts::insert_caldav_account(c, "me@cloud.example.org", 0)?;
        c.execute("UPDATE accounts SET id = ?1 WHERE id = ?2", (ID, id))?;
        Ok(())
    })
    .await
    .unwrap();
    let dav = Arc::new(FakeDav::new());
    dav.add_collection("/cal/home/", Kind::Calendar, "Home", None);
    dav.add_collection("/card/default/", Kind::AddressBook, "Contacts", None);
    let any = Arc::new(AnyDav::from(Arc::clone(&dav)));
    let mail = h.sync.services().mail.clone();
    let mut services = h
        .sync
        .services()
        .clone()
        .with_calendar(AnyCalendar::Dav(CalDav::new(
            Arc::clone(&any),
            mail,
            vec![],
        )));
    services.contacts = Some(crate::AnyContacts::Dav(crate::services::CardDav::new(any)));
    let accounts = Arc::new(ServedBy::new(ID, Arc::clone(&h.sync), services));
    let copy = CalendarCopy::new(Arc::clone(&accounts), h.db.clone());
    let dir = tempfile::tempdir().unwrap();
    let book = crate::contacts::ContactBook::new(accounts, h.db.clone(), dir.path().join("photos"));
    let told = || {
        h.drain()
            .iter()
            .filter(|e| matches!(e, mailrs_domain::ChangeEvent::AccountStateChanged { .. }))
            .count()
    };
    let now = crate::now_millis();
    let issue = Arc::new(mailrs_tls::CertIssue {
        host: "cloud.example.org".into(),
        port: 443,
        der: vec![7],
        reason: mailrs_tls::Reason::UnknownIssuer,
        pinned: None,
    });
    told();

    dav.refuse_certificate(Some(Arc::clone(&issue)));
    for _ in 0..2 {
        assert!(copy.refresh(ID, now).await.is_err());
    }
    assert_eq!((told(), pending(ID)), (1, Some(issue.clone())));
    assert_eq!(book.refresh_stale(&[ID], now).await.unwrap().failed, [ID]);
    assert_eq!(told(), 1);

    dav.refuse_certificate(None);
    copy.refresh(ID, now).await.unwrap();
    assert!(waits_beside_mail(ID), "the address book still waits");
    book.refresh_stale(&[ID], now).await.unwrap();
    assert!(!waits_beside_mail(ID));
    assert_eq!(told(), 2);

    // The list was read a moment ago and is not due, so the change shows
    // in the read of the calendar itself.
    dav.refuse_certificate(Some(issue));
    assert!(copy.refresh(ID, now + 60_000).await.is_err());
    assert!(waits_beside_mail(ID));
    crate::certificate::clear(ID);
}
