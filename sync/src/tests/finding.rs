//! Finding the servers beside mail, with a network and a probe held in
//! memory.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use mailrs_dav::Kind;
use mailrs_discover::fake::FakeNet;
use mailrs_sieve::script::Extensions;
use mailrs_store::services::{self, Miss, ServiceKind};

use crate::BackendError;
use crate::services::finding::{
    ServiceProbe, confirm_found, find_services, keep_found, pick_login, use_typed,
};

/// Takes the logins in `open` and refuses the rest; records every try.
#[derive(Default)]
struct Probe {
    open: HashSet<(String, String)>,
    sieve: Option<&'static str>,
    tried: Mutex<Vec<String>>,
}

impl ServiceProbe for Probe {
    async fn dav(
        &self,
        url: &str,
        user: &str,
        _password: &str,
        _kind: Kind,
    ) -> Result<(), BackendError> {
        self.tried.lock().unwrap().push(url.to_string());
        match self.open.contains(&(url.to_string(), user.to_string())) {
            true => Ok(()),
            false => Err(BackendError::NeedsReauth),
        }
    }

    async fn sieve(
        &self,
        host: &str,
        _port: u16,
        _user: &str,
        _password: &str,
    ) -> Result<Extensions, BackendError> {
        self.tried.lock().unwrap().push(host.to_string());
        self.sieve
            .map(Extensions::parse)
            .ok_or(BackendError::Offline("closed".into()))
    }
}

#[tokio::test]
async fn a_table_provider_is_found_with_the_user_name_that_works() {
    let probe = Probe {
        open: [(
            "https://caldav.fastmail.com/dav/calendars".to_string(),
            "me@fastmail.com".to_string(),
        )]
        .into(),
        ..Probe::default()
    };
    let found = find_services(
        &FakeNet::default(),
        &probe,
        "me@fastmail.com",
        "Fastmail",
        "imap.fastmail.com",
        "me",
        "pw",
    )
    .await;
    let caldav = found.caldav.expect("found");
    assert_eq!(caldav.user_name, "me@fastmail.com");
    assert!(caldav.confirmed);
    assert_eq!(found.sieve, None, "Fastmail's port 4190 is closed");
}

#[tokio::test]
async fn a_host_outside_the_domain_is_kept_for_a_yes_and_never_sent_the_password() {
    let net = FakeNet::default().answer_srv(
        "_caldavs._tcp.example.org",
        vec![mailrs_discover::SrvRecord {
            priority: 0,
            weight: 0,
            port: 443,
            target: "dav.hoster.net.".into(),
        }],
    );
    let probe = Probe::default();
    let found = find_services(
        &net,
        &probe,
        "me@example.org",
        "example.org",
        "mail.example.org",
        "me@example.org",
        "pw",
    )
    .await;
    let caldav = found.caldav.expect("kept");
    assert!(!caldav.confirmed);
    assert!(
        probe
            .tried
            .lock()
            .unwrap()
            .iter()
            .all(|u| !u.contains("hoster.net"))
    );
}

#[tokio::test]
async fn sieve_counts_only_with_fileinto_and_vacation() {
    let weak = Probe {
        sieve: Some("fileinto"),
        ..Probe::default()
    };
    let found = find_services(
        &FakeNet::default(),
        &weak,
        "me@example.org",
        "example.org",
        "mail.example.org",
        "me",
        "pw",
    )
    .await;
    assert_eq!(found.sieve, None);
    let full = Probe {
        sieve: Some("fileinto vacation"),
        ..Probe::default()
    };
    let found = find_services(
        &FakeNet::default(),
        &full,
        "me@example.org",
        "example.org",
        "mail.example.org",
        "me",
        "pw",
    )
    .await;
    assert_eq!(found.sieve.expect("found").url, "mail.example.org:4190");
}

#[tokio::test]
async fn a_typed_url_is_checked_and_kept_and_discovery_leaves_it_alone() {
    let db = crate::tests::store_with_imap_account().await;
    let probe = Probe {
        open: [("https://dav.example.org/".to_string(), "me".to_string())].into(),
        ..Probe::default()
    };
    assert!(
        use_typed(
            &probe,
            &db.0,
            db.1,
            ServiceKind::CalDav,
            "http://dav.example.org/",
            "me",
            "pw"
        )
        .await
        .is_err(),
        "no plain HTTP"
    );
    let typed = use_typed(
        &probe,
        &db.0,
        db.1,
        ServiceKind::CalDav,
        "dav.example.org",
        "me",
        "pw",
    )
    .await
    .unwrap();
    assert_eq!(typed.url, "https://dav.example.org/");
    let found = crate::services::finding::FoundServices {
        caldav: Some(services::FoundService {
            kind: ServiceKind::CalDav,
            url: "https://caldav.other/".into(),
            user_name: "me".into(),
            confirmed: true,
            source: "table".into(),
        }),
        ..Default::default()
    };
    keep_found(&db.0, db.1, &found).await.unwrap();
    let account_id = db.1;
    let kept =
        db.0.read(move |c| services::load(c, account_id))
            .await
            .unwrap();
    assert_eq!(
        kept[0].url, "https://dav.example.org/",
        "what the person typed wins"
    );
}

#[tokio::test]
async fn saying_yes_probes_then_confirms() {
    let db = crate::tests::store_with_imap_account().await;
    let account_id = db.1;
    let row = services::FoundService {
        kind: ServiceKind::CardDav,
        url: "https://dav.hoster.net/".into(),
        user_name: "me".into(),
        confirmed: false,
        source: "srv".into(),
    };
    db.0.write(move |c| services::save(c, account_id, &row))
        .await
        .unwrap();
    let probe = Probe {
        open: [("https://dav.hoster.net/".to_string(), "me".to_string())].into(),
        ..Probe::default()
    };
    confirm_found(&probe, &db.0, account_id, ServiceKind::CardDav, "pw")
        .await
        .unwrap();
    let kept =
        db.0.read(move |c| services::load(c, account_id))
            .await
            .unwrap();
    assert!(kept[0].confirmed);
}

/// Answers each user name's try with its own error.
struct Failing(HashMap<&'static str, BackendError>);

impl ServiceProbe for Failing {
    async fn dav(
        &self,
        _url: &str,
        user: &str,
        _password: &str,
        _kind: Kind,
    ) -> Result<(), BackendError> {
        Err(self
            .0
            .get(user)
            .cloned()
            .unwrap_or(BackendError::Unsupported))
    }

    async fn sieve(
        &self,
        _host: &str,
        _port: u16,
        _user: &str,
        _password: &str,
    ) -> Result<Extensions, BackendError> {
        Err(BackendError::Offline("closed".into()))
    }
}

async fn missed_with(errors: [(&'static str, BackendError); 2]) -> Option<Miss> {
    let probe = Failing(errors.into_iter().collect());
    find_services(
        &FakeNet::default(),
        &probe,
        "me@fastmail.com",
        "Fastmail",
        "imap.fastmail.com",
        "me",
        "pw",
    )
    .await
    .caldav_missed
}

#[tokio::test]
async fn a_refused_login_is_why_nothing_was_found_over_no_answer() {
    let missed = missed_with([
        ("me", BackendError::NeedsReauth),
        ("me@fastmail.com", BackendError::Offline("down".into())),
    ])
    .await;
    assert_eq!(missed, Some(Miss::Refused));
}

/// The host shows a self-signed certificate for `name`, which the system
/// refuses for its issuer whatever the name.
fn untrusted(name: &str) -> BackendError {
    let made = rcgen::generate_simple_self_signed(vec![name.to_string()]).unwrap();
    BackendError::Certificate(std::sync::Arc::new(mailrs_tls::CertIssue {
        host: "caldav.fastmail.com".into(),
        port: 443,
        der: made.cert.der().to_vec(),
        reason: mailrs_tls::Reason::UnknownIssuer,
        pinned: None,
    }))
}

#[tokio::test]
async fn a_server_with_an_untrusted_certificate_waits_for_a_yes_and_is_then_used() {
    let refused = || untrusted("caldav.fastmail.com");
    let probe = Failing([("me", refused()), ("me@fastmail.com", refused())].into());
    let found = find_services(
        &FakeNet::default(),
        &probe,
        "me@fastmail.com",
        "Fastmail",
        "imap.fastmail.com",
        "me",
        "pw",
    )
    .await;
    assert!(found.caldav.as_ref().is_some_and(|f| !f.confirmed));
    assert_eq!(found.caldav_missed, None);

    let (db, _, _dir) = crate::tests::store_with_imap_account().await;
    // The waiting certificates are one list for every test, by account.
    let account_id = 77_004;
    db.write(move |c| {
        c.execute(
            "INSERT INTO accounts (id, email, added_at, provider) VALUES (?1, 'own@example.org', 0, 'imap')",
            [account_id],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert!(!keep_found(&db, account_id, &found).await.unwrap());
    confirm_found(&probe, &db, account_id, ServiceKind::CalDav, "pw")
        .await
        .unwrap();
    assert!(
        crate::certificate::waits_beside_mail(account_id),
        "the certificate is asked about at once"
    );
    crate::certificate::clear(account_id);
    // A search that finds it still untrusted does not ask again.
    keep_found(&db, account_id, &found).await.unwrap();
    let kept = db
        .read(move |c| services::load(c, account_id))
        .await
        .unwrap();
    let caldav = kept.iter().find(|f| f.kind == ServiceKind::CalDav);
    assert!(caldav.is_some_and(|f| f.confirmed));
}

#[tokio::test]
async fn a_certificate_for_another_name_is_no_server_found() {
    let other = || untrusted("web.example.net");
    let missed = missed_with([("me", other()), ("me@fastmail.com", other())]).await;
    assert_eq!(missed, Some(Miss::NotFound));
}

#[tokio::test]
async fn nothing_found_is_why_over_no_answer() {
    let missed = missed_with([
        ("me", BackendError::Offline("down".into())),
        ("me@fastmail.com", BackendError::Unsupported),
    ])
    .await;
    assert_eq!(missed, Some(Miss::NotFound));
}

#[tokio::test]
async fn no_answer_anywhere_is_why() {
    let down = || BackendError::Offline("down".into());
    let missed = missed_with([("me", down()), ("me@fastmail.com", down())]).await;
    assert_eq!(missed, Some(Miss::Unreachable));
}

#[tokio::test]
async fn no_place_to_look_is_nothing_found() {
    let found = find_services(
        &FakeNet::default(),
        &Probe::default(),
        "me@example.org",
        "example.org",
        "mail.example.org",
        "me",
        "pw",
    )
    .await;
    assert_eq!(found.caldav, None);
    assert_eq!(found.carddav_missed, Some(Miss::NotFound));
}

#[tokio::test]
async fn a_found_server_has_no_miss() {
    let probe = Probe {
        open: [(
            "https://caldav.fastmail.com/dav/calendars".to_string(),
            "me".to_string(),
        )]
        .into(),
        ..Probe::default()
    };
    let found = find_services(
        &FakeNet::default(),
        &probe,
        "me@fastmail.com",
        "Fastmail",
        "imap.fastmail.com",
        "me",
        "pw",
    )
    .await;
    assert!(found.caldav.is_some());
    assert_eq!(found.caldav_missed, None);
}

#[tokio::test]
async fn the_store_keeps_why_until_a_server_is_found() {
    let db = crate::tests::store_with_imap_account().await;
    let account_id = db.1;
    let missed = crate::services::finding::FoundServices {
        caldav_missed: Some(Miss::Refused),
        ..Default::default()
    };
    keep_found(&db.0, account_id, &missed).await.unwrap();
    let kept = db.0.read(services::all_misses).await.unwrap();
    assert_eq!(kept, [(account_id, ServiceKind::CalDav, Miss::Refused)]);
    let found = crate::services::finding::FoundServices {
        caldav: Some(services::FoundService {
            kind: ServiceKind::CalDav,
            url: "https://dav.example.org/".into(),
            user_name: "me".into(),
            confirmed: true,
            source: "table".into(),
        }),
        ..Default::default()
    };
    keep_found(&db.0, account_id, &found).await.unwrap();
    assert!(db.0.read(services::all_misses).await.unwrap().is_empty());
}

/// Records the login each try carried and takes only `takes`.
struct Logins {
    takes: (String, String),
    tried: Mutex<Vec<(String, String)>>,
}

impl ServiceProbe for Logins {
    async fn dav(
        &self,
        _url: &str,
        user: &str,
        password: &str,
        _kind: Kind,
    ) -> Result<(), BackendError> {
        self.tried
            .lock()
            .unwrap()
            .push((user.to_string(), password.to_string()));
        match (user, password) == (self.takes.0.as_str(), self.takes.1.as_str()) {
            true => Ok(()),
            false => Err(BackendError::NeedsReauth),
        }
    }

    async fn sieve(
        &self,
        _host: &str,
        _port: u16,
        _user: &str,
        _password: &str,
    ) -> Result<Extensions, BackendError> {
        Err(BackendError::Offline("closed".into()))
    }
}

fn logins(user: &str, password: &str) -> Logins {
    Logins {
        takes: (user.into(), password.into()),
        tried: Mutex::default(),
    }
}

#[test]
fn a_typed_login_is_picked_from_what_was_typed_and_kept() {
    let account = ("me", "mail-pw");
    let account_login = pick_login(account, ("", ""), None).unwrap();
    assert_eq!(
        (
            account_login.user.as_str(),
            account_login.password.as_str(),
            account_login.separate
        ),
        ("me", "mail-pw", false),
        "empty fields keep the account's login"
    );
    let both = pick_login(account, (" dav-user ", "dav-pw"), None).unwrap();
    assert_eq!(
        (both.user.as_str(), both.password.as_str(), both.separate),
        ("dav-user", "dav-pw", true)
    );
    let password_only = pick_login(account, ("", "dav-pw"), None).unwrap();
    assert_eq!(
        (password_only.user.as_str(), password_only.separate),
        ("me", true)
    );
    let kept = pick_login(account, ("dav-user", ""), Some(("dav-user", "kept-pw"))).unwrap();
    assert_eq!((kept.password.as_str(), kept.separate), ("kept-pw", true));
    let own_user = pick_login(account, ("me", ""), None).unwrap();
    assert!(
        !own_user.separate,
        "the account's own user needs no new password"
    );
    assert!(
        pick_login(account, ("someone", ""), Some(("dav-user", "kept-pw"))).is_err(),
        "a new user name needs its password"
    );
}

#[tokio::test]
async fn a_typed_server_with_its_own_login_keeps_the_password_in_the_keyring_only() {
    use crate::passwords::{MemoryPasswords, PasswordStore};
    use crate::services::finding::use_typed_login;
    use std::sync::Arc;
    let db = crate::tests::store_with_imap_account().await;
    let passwords = Arc::new(MemoryPasswords::default());
    let probe = logins("dav-user", "dav-pw");
    let kept = use_typed_login(
        &probe,
        &db.0,
        Arc::clone(&passwords),
        db.1,
        ServiceKind::CardDav,
        "dav.example.org/addressbooks/me/",
        ("me", "mail-pw"),
        ("dav-user", "dav-pw"),
    )
    .await
    .unwrap();
    assert_eq!(kept.user_name, "dav-user");
    assert_eq!(
        passwords
            .load_dav(db.1, ServiceKind::CardDav)
            .unwrap()
            .as_deref(),
        Some("dav-pw")
    );
    assert_eq!(passwords.load_dav(db.1, ServiceKind::CalDav).unwrap(), None);
    assert_eq!(
        passwords.load(db.1).unwrap(),
        None,
        "the account's password is untouched"
    );
    let account_id = db.1;
    let rows =
        db.0.read(move |c| services::load(c, account_id))
            .await
            .unwrap();
    assert!(
        !format!("{rows:?}").contains("dav-pw"),
        "the store never holds the password"
    );

    // The same user name again, with no password, keeps the kept one.
    use_typed_login(
        &probe,
        &db.0,
        Arc::clone(&passwords),
        db.1,
        ServiceKind::CardDav,
        "dav.example.org/addressbooks/me/",
        ("me", "mail-pw"),
        ("dav-user", ""),
    )
    .await
    .unwrap();
    assert_eq!(
        probe.tried.lock().unwrap().last().unwrap(),
        &("dav-user".to_string(), "dav-pw".to_string())
    );

    // Back to the account's login: the server takes it, and the kept one goes.
    let account_probe = logins("me", "mail-pw");
    let back = use_typed_login(
        &account_probe,
        &db.0,
        Arc::clone(&passwords),
        db.1,
        ServiceKind::CardDav,
        "dav.example.org/addressbooks/me/",
        ("me", "mail-pw"),
        ("", ""),
    )
    .await
    .unwrap();
    assert_eq!(back.user_name, "me");
    assert_eq!(
        passwords.load_dav(db.1, ServiceKind::CardDav).unwrap(),
        None
    );
}

#[tokio::test]
async fn a_login_the_server_refuses_keeps_nothing() {
    use crate::passwords::{MemoryPasswords, PasswordStore};
    use crate::services::finding::use_typed_login;
    use std::sync::Arc;
    let db = crate::tests::store_with_imap_account().await;
    let passwords = Arc::new(MemoryPasswords::default());
    let probe = logins("dav-user", "right");
    let refused = use_typed_login(
        &probe,
        &db.0,
        Arc::clone(&passwords),
        db.1,
        ServiceKind::CalDav,
        "dav.example.org",
        ("me", "mail-pw"),
        ("dav-user", "wrong"),
    )
    .await;
    assert!(refused.is_err());
    assert_eq!(passwords.load_dav(db.1, ServiceKind::CalDav).unwrap(), None);
    let account_id = db.1;
    let rows =
        db.0.read(move |c| services::load(c, account_id))
            .await
            .unwrap();
    assert!(rows.is_empty());
}
