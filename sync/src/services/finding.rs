//! Finding the servers beside an IMAP account's mail: its calendar and
//! contacts over CalDAV and CardDAV, and its rules over ManageSieve. The
//! hints come from discovery (the provider table, RFC 6764, the
//! well-known URLs, port 4190 on the IMAP host); each is tried with the
//! account's login, the IMAP user name first and the whole address
//! second, ten seconds a try. A hint outside the address's domain is kept
//! unconfirmed and gets the password only after the person says yes. So
//! is a server whose certificate nobody accepted, unless the certificate
//! is for another name.
//! When no CalDAV or CardDAV server takes the login, the finder keeps the
//! strongest reason a try gave: a refused login, then nothing found, then
//! no answer, so Preferences can say which.

use std::future::Future;
use std::time::Duration;

use mailrs_dav::{DavApi, DavClient, Kind};
use mailrs_discover::{Hint, Net, SieveHint, Source};
use mailrs_domain::AccountId;
use mailrs_sieve::client::{ManageSieveApi, ManageSieveClient, SieveError};
use mailrs_sieve::script::Extensions;
use mailrs_store::Db;
use mailrs_store::services::{self, FoundService, Miss, ServiceKind};

use crate::certificate::Part;
use crate::{BackendError, SyncError};

const PROBE_LIMIT: Duration = Duration::from_secs(10);

pub trait ServiceProbe: Send + Sync {
    fn dav(
        &self,
        url: &str,
        user: &str,
        password: &str,
        kind: Kind,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;
    fn sieve(
        &self,
        host: &str,
        port: u16,
        user: &str,
        password: &str,
    ) -> impl Future<Output = Result<Extensions, BackendError>> + Send;
}

/// The real clients.
pub struct RealProbe;

impl ServiceProbe for RealProbe {
    async fn dav(
        &self,
        url: &str,
        user: &str,
        password: &str,
        kind: Kind,
    ) -> Result<(), BackendError> {
        let client = DavClient::new(url, kind, mailrs_dav::Login::new(user, password))
            .map_err(|e| BackendError::Refused(e.to_string()))?;
        let homes = client.homes().await.map_err(|e| match e {
            mailrs_dav::DavError::Unauthorized => BackendError::NeedsReauth,
            mailrs_dav::DavError::Certificate(issue) => BackendError::Certificate(issue),
            mailrs_dav::DavError::Network(detail) => BackendError::Offline(detail),
            other => BackendError::Refused(other.to_string()),
        })?;
        let home = match kind {
            Kind::Calendar => homes.calendar_homes.into_iter().next(),
            Kind::AddressBook => homes.addressbook,
        };
        home.map(drop).ok_or(BackendError::Unsupported)
    }

    async fn sieve(
        &self,
        host: &str,
        port: u16,
        user: &str,
        password: &str,
    ) -> Result<Extensions, BackendError> {
        let client =
            ManageSieveClient::new(host, port, mailrs_sieve::client::Login::new(user, password));
        client
            .capabilities()
            .await
            .map(|c| c.sieve)
            .map_err(|e| match e {
                SieveError::Auth(_) => BackendError::NeedsReauth,
                SieveError::Certificate(issue) => BackendError::Certificate(issue),
                SieveError::Network(detail) => BackendError::Offline(detail),
                other => BackendError::Refused(other.to_string()),
            })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundServices {
    pub caldav: Option<FoundService>,
    pub carddav: Option<FoundService>,
    pub sieve: Option<FoundService>,
    /// Why no CalDAV server was found, when none was.
    pub caldav_missed: Option<Miss>,
    /// Why no CardDAV server was found, when none was.
    pub carddav_missed: Option<Miss>,
}

/// What one try's failure says about the search: a refused login, a
/// server that answered as no calendar or contacts server, or no answer.
fn miss_of(tried: Result<Result<(), BackendError>, tokio::time::error::Elapsed>) -> Option<Miss> {
    match tried {
        Ok(Ok(())) => None,
        Ok(Err(BackendError::NeedsReauth)) => Some(Miss::Refused),
        Ok(Err(BackendError::Offline(_) | BackendError::ServerFault(_))) | Err(_) => {
            Some(Miss::Unreachable)
        }
        Ok(Err(_)) => Some(Miss::NotFound),
    }
}

fn source_word(source: Source) -> &'static str {
    match source {
        Source::Table => "table",
        Source::Srv => "srv",
        Source::WellKnown => "well-known",
        Source::Probe => "probe",
        Source::Manual => "typed",
        _ => "discovery",
    }
}

/// The IMAP user name, then the whole address when it differs.
fn users(imap_user: &str, address: &str) -> Vec<String> {
    let mut users = vec![imap_user.to_string()];
    if !imap_user.eq_ignore_ascii_case(address) {
        users.push(address.to_string());
    }
    users
}

/// Whether a certificate is refused for a server that shows one for its own
/// name, such as a self-signed one. A guessed host that shows another
/// name's certificate is most often a web host with no such server.
fn only_untrusted(tried: &Result<Result<(), BackendError>, tokio::time::error::Elapsed>) -> bool {
    matches!(tried, Ok(Err(BackendError::Certificate(issue)))
        if issue.reason != mailrs_tls::Reason::NotValidForName)
}

/// The first hint that takes a login, or one that waits for the person's
/// yes: a server outside their domain, or one whose certificate nobody
/// accepted. Failing both, why, the strongest reason any try gave.
async fn dav<P: ServiceProbe>(
    probe: &P,
    hints: &[Hint],
    users: &[String],
    password: &str,
    kind: Kind,
    service: ServiceKind,
) -> Result<FoundService, Miss> {
    let mut waiting = None;
    let mut missed: Option<Miss> = None;
    for hint in hints {
        let asks = || FoundService {
            kind: service,
            url: hint.url.clone(),
            user_name: users[0].clone(),
            confirmed: false,
            source: source_word(hint.source).into(),
        };
        if hint.confirm {
            waiting.get_or_insert_with(asks);
            continue;
        }
        for user in users {
            let tried =
                tokio::time::timeout(PROBE_LIMIT, probe.dav(&hint.url, user, password, kind)).await;
            if only_untrusted(&tried) {
                waiting.get_or_insert_with(asks);
            }
            match miss_of(tried) {
                None => {
                    return Ok(FoundService {
                        kind: service,
                        url: hint.url.clone(),
                        user_name: user.clone(),
                        confirmed: true,
                        source: source_word(hint.source).into(),
                    });
                }
                miss => missed = missed.max(miss),
            }
        }
    }
    // With no hint to try, nothing was found.
    waiting.ok_or(missed.unwrap_or(Miss::NotFound))
}

async fn sieve<P: ServiceProbe>(
    probe: &P,
    hints: &[SieveHint],
    users: &[String],
    password: &str,
) -> Option<FoundService> {
    for hint in hints.iter().filter(|h| !h.confirm) {
        for user in users {
            let tried = tokio::time::timeout(
                PROBE_LIMIT,
                probe.sieve(&hint.host, hint.port, user, password),
            )
            .await;
            if let Ok(Ok(extensions)) = tried {
                if !extensions.usable() {
                    return None;
                }
                return Some(FoundService {
                    kind: ServiceKind::Sieve,
                    url: format!("{}:{}", hint.host, hint.port),
                    user_name: user.clone(),
                    confirmed: true,
                    source: source_word(hint.source).into(),
                });
            }
        }
    }
    None
}

pub async fn find_services<N: Net, P: ServiceProbe>(
    net: &N,
    probe: &P,
    address: &str,
    provider_name: &str,
    imap_host: &str,
    imap_user: &str,
    password: &str,
) -> FoundServices {
    let hints = mailrs_discover::dav_hints(net, address, provider_name, imap_host).await;
    let users = users(imap_user, address);
    let (caldav, carddav, sieve) = tokio::join!(
        dav(
            probe,
            &hints.caldav,
            &users,
            password,
            Kind::Calendar,
            ServiceKind::CalDav
        ),
        dav(
            probe,
            &hints.carddav,
            &users,
            password,
            Kind::AddressBook,
            ServiceKind::CardDav
        ),
        sieve(probe, &hints.sieve, &users, password),
    );
    FoundServices {
        caldav: caldav.clone().ok(),
        carddav: carddav.clone().ok(),
        sieve,
        caldav_missed: caldav.err(),
        carddav_missed: carddav.err(),
    }
}

/// Keeps what was found, leaving a URL the person typed as it is and a
/// server found before when nothing was found now. Answers whether a
/// confirmed server is new or moved, so the account's services need
/// building again.
pub async fn keep_found(
    db: &Db,
    account_id: AccountId,
    found: &FoundServices,
) -> Result<bool, SyncError> {
    let found = found.clone();
    Ok(db
        .write(move |c| {
            let held = services::load(c, account_id)?;
            for (kind, found, missed) in [
                (ServiceKind::CalDav, &found.caldav, found.caldav_missed),
                (ServiceKind::CardDav, &found.carddav, found.carddav_missed),
            ] {
                services::save_miss(c, account_id, kind, missed.filter(|_| found.is_none()))?;
            }
            let mut changed = false;
            for new in [found.caldav, found.carddav, found.sieve]
                .into_iter()
                .flatten()
            {
                let old = held.iter().find(|h| h.kind == new.kind);
                // A server in use does not give way to one that waits for a yes.
                let in_use = old.is_some_and(|o| o.confirmed) && !new.confirmed;
                if in_use || old.is_some_and(|o| o.source == "typed") || old == Some(&new) {
                    continue;
                }
                changed |= new.confirmed;
                services::save(c, account_id, &new)?;
            }
            Ok(changed)
        })
        .await?)
}

/// The provider table's CalDAV and CardDAV servers for an account that
/// signed in through the browser and keeps no password a DAV server
/// takes. A server counts as confirmed only when the table names it for
/// the account's provider and it shares a site with the JMAP session at
/// `session_url`: the session's token goes to it, and to no host found
/// any other way. Nothing is probed, since a probe would spend the token.
/// A row kept before is replaced unless the person typed it, and the
/// reason the store keeps for a server that refused the token stays while
/// the server does not move, so the account goes on asking for an app
/// password instead of refreshing.
/// Answers what the account can use, and whether a confirmed server is
/// new or moved.
pub async fn keep_oauth_table(
    db: &Db,
    account: &mailrs_domain::Account,
    session_url: &str,
) -> Result<(FoundServices, bool), SyncError> {
    let services = mailrs_discover::jmap_named(account.provider_name())
        .and_then(|p| p.imap_host)
        .map(|host| mailrs_discover::services_of(&host))
        .unwrap_or_default();
    let row = |kind, url: Option<String>| {
        url.filter(|url| mailrs_dav::shares_site(session_url, url))
            .map(|url| FoundService {
                kind,
                url,
                user_name: account.email.clone(),
                confirmed: true,
                source: source_word(Source::Table).into(),
            })
    };
    let table = [
        row(ServiceKind::CalDav, services.caldav),
        row(ServiceKind::CardDav, services.carddav),
    ];
    let account_id = account.id;
    Ok(db
        .write(move |c| {
            let held = services::load(c, account_id)?;
            let mut refused: Vec<ServiceKind> = services::all_misses(c)?
                .into_iter()
                .filter(|(id, _, miss)| *id == account_id && *miss == Miss::Refused)
                .map(|(_, kind, _)| kind)
                .collect();
            let mut found = FoundServices::default();
            let mut changed = false;
            for new in table.into_iter().flatten() {
                let old = held.iter().find(|h| h.kind == new.kind);
                if old.is_some_and(|o| o.source == "typed") {
                    continue;
                }
                if old != Some(&new) {
                    // A server at a new address gets its own try.
                    changed = true;
                    services::save(c, account_id, &new)?;
                    services::save_miss(c, account_id, new.kind, None)?;
                    refused.retain(|kind| *kind != new.kind);
                }
                let (usable, missed) = match new.kind {
                    ServiceKind::CalDav => (&mut found.caldav, &mut found.caldav_missed),
                    _ => (&mut found.carddav, &mut found.carddav_missed),
                };
                match refused.contains(&new.kind) {
                    true => *missed = Some(Miss::Refused),
                    false => *usable = Some(new),
                }
            }
            Ok((found, changed))
        })
        .await?)
}

/// A URL the person typed for `kind`, checked with the login and kept.
pub async fn use_typed<P: ServiceProbe>(
    probe: &P,
    db: &Db,
    account_id: AccountId,
    kind: ServiceKind,
    url: &str,
    user: &str,
    password: &str,
) -> Result<FoundService, SyncError> {
    let url = https_url(url).ok_or_else(|| BackendError::Refused(https_only()))?;
    let found = typed(probe, kind, url, user, password).await?;
    let kept = found.clone();
    db.write(move |c| services::save(c, account_id, &kept))
        .await?;
    Ok(found)
}

/// The login a typed server is checked and kept with. It holds a password,
/// so it has no `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct Picked {
    pub user: String,
    pub password: String,
    /// The server has a login of its own: its password goes to the
    /// keyring beside the account's.
    pub separate: bool,
}

/// Which login a typed server takes. Both fields empty keeps the
/// account's login. A user name alone keeps the password already kept for
/// that user on this server, or the account's when the user is the
/// account's own. A password alone is a new password for the account's
/// user name. `kept` is the typed row's user name and the password kept
/// for it.
pub fn pick_login(
    account: (&str, &str),
    typed: (&str, &str),
    kept: Option<(&str, &str)>,
) -> Result<Picked, BackendError> {
    let (user, password) = (typed.0.trim(), typed.1);
    let own = |user: &str, password: &str, separate| Picked {
        user: user.to_string(),
        password: password.to_string(),
        separate,
    };
    match (user.is_empty(), password.is_empty()) {
        (true, true) => Ok(own(account.0, account.1, false)),
        (true, false) => Ok(own(account.0, password, true)),
        (false, false) => Ok(own(user, password, true)),
        (false, true) => match kept {
            Some((kept_user, kept_password)) if kept_user == user => {
                Ok(own(user, kept_password, true))
            }
            _ if user == account.0 => Ok(own(account.0, account.1, false)),
            _ => Err(BackendError::Refused(mailrs_domain::translate::gettext(
                "Enter the password for that user name.",
            ))),
        },
    }
}

/// A URL the person typed for `kind`, with the login they typed beside it
/// (empty for the account's), checked, then kept. A login of its own keeps
/// its password in the keyring only after the server took it, and an
/// account login clears any password kept before, so the row and the
/// keyring never disagree.
#[allow(clippy::too_many_arguments)]
pub async fn use_typed_login<P: ServiceProbe, S: crate::passwords::PasswordStore + 'static>(
    probe: &P,
    db: &Db,
    passwords: std::sync::Arc<S>,
    account_id: AccountId,
    kind: ServiceKind,
    url: &str,
    account: (&str, &str),
    typed_login: (&str, &str),
) -> Result<FoundService, SyncError> {
    let url = https_url(url).ok_or_else(|| BackendError::Refused(https_only()))?;
    let held = db.read(move |c| services::load(c, account_id)).await?;
    let row = held
        .into_iter()
        .find(|h| h.kind == kind && h.source == "typed");
    let kept_password = match &row {
        Some(_) => {
            let store = std::sync::Arc::clone(&passwords);
            tokio::task::spawn_blocking(move || store.load_dav(account_id, kind))
                .await
                .map_err(|err| BackendError::Refused(err.to_string()))??
        }
        None => None,
    };
    let kept = row
        .as_ref()
        .zip(kept_password.as_deref())
        .map(|(row, password)| (row.user_name.as_str(), password));
    let login = pick_login(account, typed_login, kept)?;
    let found = typed(probe, kind, url, &login.user, &login.password).await?;
    let (store, password) = (passwords, login.password);
    tokio::task::spawn_blocking(move || match login.separate {
        true => store.save_dav(account_id, kind, &password),
        false => store.delete_dav(account_id, kind),
    })
    .await
    .map_err(|err| BackendError::Refused(err.to_string()))??;
    let kept = found.clone();
    db.write(move |c| services::save(c, account_id, &kept))
        .await?;
    Ok(found)
}

/// What an address under any scheme but HTTPS is refused with.
pub(crate) fn https_only() -> String {
    mailrs_domain::translate::gettext(
        "Penguin Mail reaches calendar and contact servers over HTTPS only.",
    )
}

/// A CalDAV or CardDAV address as the person typed it, in the form the
/// client takes: a bare host stands for its root, over HTTPS. `None` for
/// an address under any other scheme, which nothing is sent to.
pub(crate) fn https_url(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let url = match typed.split_once("://") {
        Some((scheme, _)) if scheme.eq_ignore_ascii_case("https") => typed.to_string(),
        Some(_) => return None,
        None => format!("https://{typed}"),
    };
    Some(match url.trim_end_matches('/').matches('/').count() {
        // "https://host" becomes "https://host/".
        2 => format!("{}/", url.trim_end_matches('/')),
        _ => url,
    })
}

/// The server at `url` for `kind`, once it took the login. The person
/// typed the address, which is their yes to sending the password there
/// and nowhere else. Nothing is kept.
pub(crate) async fn typed<P: ServiceProbe>(
    probe: &P,
    kind: ServiceKind,
    url: String,
    user: &str,
    password: &str,
) -> Result<FoundService, SyncError> {
    let dav_kind = match kind {
        ServiceKind::CalDav => Kind::Calendar,
        ServiceKind::CardDav => Kind::AddressBook,
        ServiceKind::Sieve => return Err(BackendError::Unsupported.into()),
    };
    tokio::time::timeout(PROBE_LIMIT, probe.dav(&url, user, password, dav_kind))
        .await
        .map_err(|_| BackendError::Offline("the server took too long".into()))??;
    Ok(FoundService {
        kind,
        url,
        user_name: user.to_string(),
        confirmed: true,
        source: "typed".into(),
    })
}

/// The person said yes to the server kept for `kind`: try the login
/// there now, and use it once it works.
pub async fn confirm_found<P: ServiceProbe>(
    probe: &P,
    db: &Db,
    account_id: AccountId,
    kind: ServiceKind,
    password: &str,
) -> Result<(), SyncError> {
    let held = db.read(move |c| services::load(c, account_id)).await?;
    let mut row = held
        .into_iter()
        .find(|h| h.kind == kind)
        .ok_or(BackendError::NotFound)?;
    match kind {
        ServiceKind::CalDav | ServiceKind::CardDav => {
            let dav_kind = if kind == ServiceKind::CalDav {
                Kind::Calendar
            } else {
                Kind::AddressBook
            };
            let tried = tokio::time::timeout(
                PROBE_LIMIT,
                probe.dav(&row.url, &row.user_name, password, dav_kind),
            )
            .await
            .map_err(|_| BackendError::Offline("the server took too long".into()))?;
            match tried {
                Ok(()) => {}
                // The windows ask about the certificate, and the server gets
                // no password before the answer.
                Err(BackendError::Certificate(issue)) => {
                    let part = match kind {
                        ServiceKind::CardDav => Part::Contacts,
                        _ => Part::Calendar,
                    };
                    crate::certificate::note(account_id, part, issue);
                }
                Err(err) => return Err(err.into()),
            }
        }
        ServiceKind::Sieve => return Err(BackendError::Unsupported.into()),
    }
    row.confirmed = true;
    db.write(move |c| services::save(c, account_id, &row))
        .await?;
    Ok(())
}
