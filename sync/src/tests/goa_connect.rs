//! A Gmail account signed in through the desktop's Online Accounts: how it
//! links, how it connects, and what it does when Online Accounts changes.

use std::sync::Arc;

use mailrs_domain::{Account, GmailSignIn};
use mailrs_gmail::AccessSource;
use mailrs_imap::Login;
use mailrs_store::{Db, accounts};
use wiremock::MockServer;

use super::connector::{built_in_clients_answering, come_back_from_google, gmail_account, store};
use crate::config::Config;
use crate::connect::gmail_route::{GmailImapSignIn, GoaAccess, goa_imap_sign_in};
use crate::goa::fake::FakeAccounts;
use crate::goa::{GoaAccount, GoaError};
use crate::passwords::Secrets;
use crate::services::AnyMail;
use crate::sign_in::calendar_consent;
use crate::sign_in::goa_link::{LinkError, link};
use crate::{Clients, Connected, Connector};

const NOW: i64 = 1_700_000_000_000;

fn dana() -> GoaAccount {
    GoaAccount {
        id: "account_1_0".into(),
        identity: "dana@example.com".into(),
        presentation: "dana@example.com".into(),
        mail_disabled: false,
        calendar_disabled: false,
        contacts_disabled: false,
        attention_needed: false,
    }
}

/// A build with the built-in Google client, which carries the calendar.
fn built_in() -> Clients {
    Clients {
        google: Some(mailrs_gmail::OAuthClient::new("cid", "secret")),
        ..Clients::default()
    }
}

fn reach(db: &Db, goa: &Arc<FakeAccounts>, clients: Clients) -> Connector {
    Connector {
        db: db.clone(),
        config: Config::default(),
        clients,
        secrets: Secrets::memory(),
        goa: goa.clone(),
    }
}

fn on_dana() -> GmailSignIn {
    GmailSignIn::OnlineAccounts {
        goa_id: "account_1_0".into(),
    }
}

async fn sign_in(db: &Db, id: i64) -> GmailSignIn {
    db.read(move |c| accounts::gmail_sign_in(c, id))
        .await
        .unwrap()
}

async fn linked_account(db: &Db) -> Account {
    let email = "dana@example.com";
    db.write(move |c| {
        let id = accounts::insert_account(c, email, 0)?;
        accounts::set_gmail_sign_in(c, id, &on_dana())
    })
    .await
    .unwrap();
    db.read(move |c| accounts::account_by_email(c, email))
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn linking_keeps_a_new_address_on_goa_and_imap() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());

    let account = link(&reach(&db, &goa, Clients::default()), &dana(), NOW)
        .await
        .unwrap();

    assert_eq!(sign_in(&db, account.id).await, on_dana());
}

#[tokio::test]
async fn a_token_online_accounts_refuses_asks_for_a_sign_in_there() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    goa.refuse_next_token(GoaError::NotAuthorized);

    let refused = link(&reach(&db, &goa, Clients::default()), &dana(), NOW).await;

    assert!(
        matches!(refused, Err(LinkError::SignInAgain)),
        "{refused:?}"
    );
    assert!(
        db.read(accounts::list_accounts).await.unwrap().is_empty(),
        "no account row"
    );
}

#[tokio::test]
async fn linking_refuses_an_account_with_mail_turned_off() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    let off = GoaAccount {
        mail_disabled: true,
        ..dana()
    };
    goa.add(off.clone());

    let refused = link(&reach(&db, &goa, Clients::default()), &off, NOW).await;

    assert!(matches!(refused, Err(LinkError::MailOff)), "{refused:?}");
    assert!(db.read(accounts::list_accounts).await.unwrap().is_empty());
}

#[tokio::test]
async fn linking_an_address_the_store_holds_is_refused_and_changes_nothing() {
    let (db, _dir) = store().await;
    let held = gmail_account(&db).await;
    let goa = FakeAccounts::new();
    let same = GoaAccount {
        identity: "Me@Gmail.com".into(),
        ..dana()
    };
    goa.add(same.clone());

    let refused = link(&reach(&db, &goa, Clients::default()), &same, NOW).await;

    assert!(
        matches!(refused, Err(LinkError::Taken { .. })),
        "{refused:?}"
    );
    assert_eq!(
        sign_in(&db, held.id).await,
        GmailSignIn::BuiltInApi,
        "removing the account and adding it again changes the sign-in"
    );
}

#[tokio::test]
async fn a_goa_account_writes_no_mail_token_to_the_keyring() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let reach = reach(&db, &goa, Clients::default());

    let account = link(&reach, &dana(), NOW).await.unwrap();
    reach.connect(&account).await.ok();

    assert_eq!(reach.secrets.google.load("dana@example.com").unwrap(), None);
}

#[tokio::test]
async fn a_goa_account_left_on_the_api_still_reads_its_mail_over_imap() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;

    let Connected::Ready(services) = reach(&db, &goa, Clients::default())
        .connect(&account)
        .await
        .unwrap()
    else {
        panic!("the account should be ready");
    };

    assert!(matches!(services.mail, AnyMail::GmailImap(_)));
}

#[tokio::test]
async fn a_goa_imap_account_hands_the_seam_a_token_login() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;
    let connector = reach(&db, &goa, Clients::default());

    let sign_in = goa_imap_sign_in(&connector, &account, &dana());

    let GmailImapSignIn::Token(source) = sign_in else {
        panic!("a GOA account signs in with a token");
    };
    assert_eq!(
        source.login(false).await.unwrap(),
        Login::bearer("dana@example.com", "t1")
    );
}

#[tokio::test]
async fn a_goa_imap_account_connects_to_gmail_over_imap() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;

    let Connected::Ready(services) = reach(&db, &goa, Clients::default())
        .connect(&account)
        .await
        .unwrap()
    else {
        panic!("the account should be ready");
    };

    assert!(matches!(services.mail, AnyMail::GmailImap(_)));
}

#[tokio::test]
async fn an_imap_login_asked_again_after_a_refusal_renews_the_token_once() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;
    let connector = reach(&db, &goa, Clients::default());
    let GmailImapSignIn::Token(source) = goa_imap_sign_in(&connector, &account, &dana()) else {
        panic!("a GOA account signs in with a token");
    };

    source.login(false).await.unwrap();
    let renewed = source.login(true).await.unwrap();

    assert_eq!(renewed, Login::bearer("dana@example.com", "t2"));
    assert_eq!(goa.ensure_calls(), 1);
}

#[tokio::test]
async fn a_login_refused_by_online_accounts_is_an_auth_error() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;
    let connector = reach(&db, &goa, Clients::default());
    let GmailImapSignIn::Token(source) = goa_imap_sign_in(&connector, &account, &dana()) else {
        panic!("a GOA account signs in with a token");
    };

    goa.refuse_next_token(GoaError::NotAuthorized);

    assert!(matches!(
        source.login(false).await,
        Err(mailrs_imap::ImapError::Auth { .. })
    ));
}

/// The built-in client's token, which carries the calendar.
fn keep_calendar_token(connector: &Connector) {
    connector
        .secrets
        .google
        .save("dana@example.com", "rt")
        .unwrap();
}

#[tokio::test]
async fn mail_turned_off_keeps_the_calendar_and_stops_the_mail() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;
    let connector = reach(&db, &goa, built_in());
    keep_calendar_token(&connector);
    goa.set("account_1_0", |a| a.mail_disabled = true);

    let Connected::Ready(services) = connector.connect(&account).await.unwrap() else {
        panic!("the account should be ready");
    };

    assert!(matches!(services.mail, AnyMail::NoMail(_)));
    assert!(services.calendar.is_some());
}

#[tokio::test]
async fn a_removed_account_relinks_by_its_address_with_the_new_id() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(GoaAccount {
        id: "account_9_0".into(),
        ..dana()
    });
    let account = linked_account(&db).await;

    let connected = reach(&db, &goa, Clients::default())
        .connect(&account)
        .await
        .unwrap();

    assert!(matches!(connected, Connected::Ready(_)));
    let now = sign_in(&db, account.id).await;
    assert_eq!(now.goa_id(), Some("account_9_0"));
}

#[tokio::test]
async fn a_removed_account_with_no_match_keeps_its_mail_and_calendar() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    let account = linked_account(&db).await;
    let connector = reach(&db, &goa, built_in());
    keep_calendar_token(&connector);

    let Connected::Ready(services) = connector.connect(&account).await.unwrap() else {
        panic!("the account should be ready");
    };

    assert!(matches!(services.mail, AnyMail::NoMail(_)));
    assert!(services.calendar.is_some());
    let still = db.read(accounts::list_accounts).await.unwrap();
    assert_eq!(still.len(), 1, "nothing is deleted");
}

#[tokio::test(start_paused = true)]
async fn an_unreachable_online_accounts_starts_the_account_without_mail() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    let account = linked_account(&db).await;
    goa.hang(true);
    let connector = reach(&db, &goa, built_in());
    keep_calendar_token(&connector);

    let Connected::Ready(services) = connector.connect(&account).await.unwrap() else {
        panic!("the account should be ready");
    };

    assert!(matches!(services.mail, AnyMail::NoMail(_)));
    assert!(services.calendar.is_some(), "the calendar keeps running");
}

#[tokio::test]
async fn the_calendar_consent_keeps_a_goa_account_on_goa() {
    let (db, _dir) = store().await;
    let me = gmail_account(&db).await;
    let id = me.id;
    db.write(move |c| accounts::set_gmail_sign_in(c, id, &on_dana()))
        .await
        .unwrap();
    let server = MockServer::start().await;
    let goa = FakeAccounts::new();
    let connector = reach(
        &db,
        &goa,
        built_in_clients_answering(&server, "me@gmail.com").await,
    );
    let mut hinted = None;

    let signed = calendar_consent(&connector, &me, None, |url: &str| {
        hinted = Some(url.to_string());
        come_back_from_google(url)
    })
    .await
    .unwrap();

    assert_eq!(signed.id, me.id);
    assert_eq!(sign_in(&db, id).await, on_dana());
    assert_eq!(
        connector
            .secrets
            .google
            .load("me@gmail.com")
            .unwrap()
            .as_deref(),
        Some("rt-new")
    );
    assert!(
        hinted.unwrap().contains("login_hint=me%40gmail.com"),
        "the consent names the account"
    );
}

/// An IMAP account that already holds Dana's address.
async fn dana_on_imap(db: &Db) -> Account {
    db.write(|c| accounts::insert_imap_account(c, "dana@example.com", "Work", 0))
        .await
        .unwrap();
    db.read(|c| accounts::account_by_email(c, "dana@example.com"))
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn an_address_a_mail_account_holds_is_refused_while_online_accounts_has_mail_on() {
    let (db, _dir) = store().await;
    let mail = dana_on_imap(&db).await;
    let goa = FakeAccounts::new();
    goa.add(dana());

    let refused = link(&reach(&db, &goa, Clients::default()), &dana(), NOW).await;

    let Err(err @ LinkError::MailTaken { .. }) = refused else {
        panic!("{refused:?}");
    };
    // The words say how to get what the person wants.
    assert!(err.to_string().contains("turn Mail off"), "{err}");
    let all = db.read(accounts::list_accounts).await.unwrap();
    assert_eq!(all.iter().map(|a| a.id).collect::<Vec<_>>(), [mail.id]);
}

#[tokio::test]
async fn an_address_a_mail_account_holds_joins_as_a_calendar_account_when_mail_is_off() {
    let (db, _dir) = store().await;
    let mail = dana_on_imap(&db).await;
    let goa = FakeAccounts::new();
    let off = GoaAccount {
        mail_disabled: true,
        ..dana()
    };
    goa.add(off.clone());

    let twin = link(&reach(&db, &goa, Clients::default()), &off, NOW)
        .await
        .unwrap();

    assert!(twin.mail_off && !twin.serves_mail());
    assert_ne!(twin.id, mail.id);
    assert_eq!(sign_in(&db, twin.id).await, on_dana());
    let found = db
        .read(|c| accounts::account_by_email(c, "dana@example.com"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(found.id, mail.id, "the address still means the mailbox");
}

#[tokio::test]
async fn a_calendar_account_stays_without_mail_when_online_accounts_turns_mail_on() {
    let (db, _dir) = store().await;
    dana_on_imap(&db).await;
    let goa = FakeAccounts::new();
    let off = GoaAccount {
        mail_disabled: true,
        ..dana()
    };
    goa.add(off.clone());
    let connector = reach(&db, &goa, built_in());
    let twin = link(&connector, &off, NOW).await.unwrap();
    keep_calendar_token(&connector);
    goa.set("account_1_0", |a| a.mail_disabled = false);

    let Connected::Ready(services) = connector.connect(&twin).await.unwrap() else {
        panic!("the account should be ready");
    };

    assert!(matches!(services.mail, AnyMail::NoMail(_)));
    assert!(services.calendar.is_some(), "its calendar runs");
}

#[tokio::test]
async fn a_calendar_account_beside_a_mail_account_is_not_offered_to_link_a_third_time() {
    let (db, _dir) = store().await;
    dana_on_imap(&db).await;
    let goa = FakeAccounts::new();
    let off = GoaAccount {
        mail_disabled: true,
        ..dana()
    };
    goa.add(off.clone());
    let connector = reach(&db, &goa, Clients::default());
    link(&connector, &off, NOW).await.unwrap();

    let again = link(&connector, &off, NOW).await;

    assert!(matches!(again, Err(LinkError::Taken { .. })), "{again:?}");
}

async fn ready(connector: &Connector, account: &Account) -> crate::AccountServices {
    match connector.connect(account).await.unwrap() {
        Connected::Ready(services) => services,
        Connected::NeedsSignIn(_) => panic!("the account should be ready"),
    }
}

#[tokio::test]
async fn online_accounts_token_reads_the_calendar_of_an_account_with_no_google_token() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;

    let services = ready(&reach(&db, &goa, built_in()), &account).await;

    assert!(services.calendar.is_some() && services.contacts.is_some());
    assert_eq!(
        services.withheld(),
        crate::Withheld {
            drive: true,
            ..crate::Withheld::NONE
        },
        "the token carries everything but Drive"
    );
}

#[tokio::test]
async fn an_account_with_a_google_token_keeps_its_calendar_there() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(dana());
    let account = linked_account(&db).await;
    let connector = reach(&db, &goa, built_in());
    keep_calendar_token(&connector);

    let services = ready(&connector, &account).await;

    assert!(!services.withheld().drive, "that token carries Drive");
}

#[tokio::test]
async fn a_calendar_or_contacts_switched_off_in_online_accounts_stays_off() {
    let (db, _dir) = store().await;
    let goa = FakeAccounts::new();
    goa.add(GoaAccount {
        calendar_disabled: true,
        contacts_disabled: true,
        ..dana()
    });
    let account = linked_account(&db).await;

    let services = ready(&reach(&db, &goa, built_in()), &account).await;

    assert!(services.calendar.is_none() && services.contacts.is_none());
}

/// How many events of Dana's calendar the views read.
async fn events_shown(db: &Db, id: mailrs_domain::AccountId) -> usize {
    use mailrs_store::calendar::{CalendarScope, occurrences};
    db.read(move |c| occurrences(c, &[id], 0, 10, CalendarScope::Shown))
        .await
        .unwrap()
        .len()
}

#[tokio::test]
async fn only_a_calendar_the_person_switched_off_hides_its_events() {
    use mailrs_domain::calendar::{Calendar, Event};
    let (db, _dir) = store().await;
    let account = linked_account(&db).await;
    let id = account.id;
    db.write(move |c| {
        let own = Calendar {
            id: "dana".into(),
            shown: true,
            ..Calendar::default()
        };
        mailrs_store::calendar::save_calendars(c, id, &[own])?;
        let lunch = Event {
            calendar: "dana".into(),
            id: "lunch".into(),
            start: 1,
            end: 2,
            ..Event::default()
        };
        mailrs_store::calendar::save_events(c, id, &[lunch], 0)
    })
    .await
    .unwrap();
    let off = GoaAccount {
        calendar_disabled: true,
        ..dana()
    };

    // Online Accounts holds no such account, or has its calendar on.
    for (held, shown) in [
        (None, 1),
        (Some(dana()), 1),
        (Some(off), 0),
        (None, 0),
        (Some(dana()), 1),
    ] {
        let goa = FakeAccounts::new();
        if let Some(held) = held {
            goa.add(held);
        }
        ready(&reach(&db, &goa, Clients::default()), &account).await;
        assert_eq!(events_shown(&db, id).await, shown);
    }
}

#[tokio::test]
async fn an_account_with_mail_off_still_reads_its_calendar() {
    let (db, _dir) = store().await;
    let account = linked_account(&db).await;
    let twin = Account {
        mail_off: true,
        ..account.clone()
    };
    let switched_off = GoaAccount {
        mail_disabled: true,
        ..dana()
    };
    let wants_sign_in = GoaAccount {
        attention_needed: true,
        ..dana()
    };

    for (held, account) in [
        (switched_off, &account),
        (wants_sign_in, &account),
        (dana(), &twin),
    ] {
        let goa = FakeAccounts::new();
        goa.add(held);
        let services = ready(&reach(&db, &goa, Clients::default()), account).await;

        assert!(matches!(services.mail, AnyMail::NoMail(_)));
        assert!(services.calendar.is_some());
    }
}

#[tokio::test]
async fn a_refused_calendar_token_asks_online_accounts_once_and_then_says_so() {
    let goa = FakeAccounts::new();
    goa.add(dana());
    let access = GoaAccess(crate::goa::GoaTokens::new(
        goa.clone(),
        "account_1_0".into(),
    ));

    access.access(false).await.unwrap();
    access.access(true).await.unwrap();
    assert_eq!(goa.ensure_calls(), 1);

    goa.refuse_next_token(GoaError::NotAuthorized);
    assert!(matches!(
        access.access(true).await,
        Err(mailrs_gmail::GmailError::NeedsReauth)
    ));
}
