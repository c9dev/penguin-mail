//! The certificates each account's connections were refused for, kept for
//! the "Review Certificate" button. Only the newest per part of an account,
//! and only in memory: a restart connects again and finds them again.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use mailrs_domain::AccountId;
use mailrs_tls::CertIssue;

use crate::{Accounts, BackendError, SyncError};

/// The part of an account whose server showed the certificate. Each may
/// have a server of its own, so one that connects says nothing about the
/// others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Part {
    Mail,
    Calendar,
    Contacts,
    /// A server the person is typing, which the account does not use yet.
    Typed,
}

static PENDING: Mutex<BTreeMap<(AccountId, Part), Arc<CertIssue>>> = Mutex::new(BTreeMap::new());

fn with<T>(f: impl FnOnce(&mut BTreeMap<(AccountId, Part), Arc<CertIssue>>) -> T) -> T {
    f(&mut PENDING.lock().unwrap_or_else(PoisonError::into_inner))
}

/// Remembers `issue` as what `part` of `account` waits for the person to
/// review. Whether that is news.
pub fn note(account: AccountId, part: Part, issue: Arc<CertIssue>) -> bool {
    with(|all| all.insert((account, part), Arc::clone(&issue))) != Some(issue)
}

/// `part` of `account` no longer waits: it connected, or it is gone.
/// Whether it waited before.
pub fn settle(account: AccountId, part: Part) -> bool {
    with(|all| all.remove(&(account, part))).is_some()
}

/// Keeps what a read of `part` said about its server's certificate, and
/// tells the windows when that is news. A read that failed for another
/// reason says nothing about it.
pub(crate) async fn heard(
    accounts: &impl Accounts,
    account: AccountId,
    part: Part,
    failed: Option<&SyncError>,
) {
    // A read may end after its account was removed, and the next account
    // may take the id.
    let Some(sync) = accounts.account(account) else {
        return;
    };
    let news = match failed {
        None => settle(account, part),
        Some(SyncError::Backend(BackendError::Certificate(issue))) => {
            note(account, part, Arc::clone(issue))
        }
        Some(_) => false,
    };
    if news && let Err(err) = sync.restate().await {
        tracing::warn!(account, error = %err, "could not say how the account is doing");
    }
}

/// The certificate `account` waits on, if any.
pub fn pending(account: AccountId) -> Option<Arc<CertIssue>> {
    with(|all| {
        all.iter()
            .find(|((id, part), _)| *id == account && *part != Part::Typed)
            .map(|(_, issue)| Arc::clone(issue))
    })
}

/// What a review calls its certificate: the server and the SHA-256
/// fingerprint. One certificate often serves several ports of a home
/// server, and a yes counts for the one that was shown.
pub fn name(issue: &CertIssue) -> String {
    let sha256 = mailrs_tls::to_hex(&issue.fingerprint());
    format!("{}:{}:{sha256}", issue.host, issue.port)
}

/// The certificate [`name`] calls `named`, when `account` waits on it.
pub fn named(account: AccountId, named: &str) -> Option<Arc<CertIssue>> {
    with(|all| {
        all.iter()
            .find(|((id, _), issue)| *id == account && name(issue) == named)
            .map(|(_, issue)| Arc::clone(issue))
    })
}

/// Whether the account's calendar or contacts wait for a review. Its mail
/// says so through the account's state.
pub fn waits_beside_mail(account: AccountId) -> bool {
    with(|all| {
        [Part::Calendar, Part::Contacts]
            .iter()
            .any(|part| all.contains_key(&(account, *part)))
    })
}

/// The person accepted `issue`: no part of `account` waits on it.
pub fn accepted(account: AccountId, issue: &CertIssue) {
    with(|all| all.retain(|(id, _), held| *id != account || held.pin() != issue.pin()));
}

/// Forgets everything `account` waited on.
pub fn clear(account: AccountId) {
    with(|all| all.retain(|(id, _), _| *id != account));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn issue(host: &str) -> Arc<CertIssue> {
        Arc::new(CertIssue {
            host: host.into(),
            port: 443,
            der: vec![1, 2, 3],
            reason: mailrs_tls::Reason::UnknownIssuer,
            pinned: None,
        })
    }

    #[test]
    fn each_part_of_an_account_waits_on_its_own() {
        let id = 77_002;
        assert!(note(id, Part::Calendar, issue("cal.example")));
        assert!(!note(id, Part::Calendar, issue("cal.example")), "no news");
        assert!(note(id, Part::Contacts, issue("book.example")));
        assert!(!settle(id, Part::Mail));
        assert!(waits_beside_mail(id), "mail that connects settles no other");

        accepted(id, &issue("cal.example"));
        assert_eq!(pending(id), Some(issue("book.example")));
        assert!(settle(id, Part::Contacts));
        assert!(!waits_beside_mail(id));
    }

    #[test]
    fn a_server_being_typed_raises_no_notice() {
        let id = 77_003;
        note(id, Part::Typed, issue("typed.example"));
        assert_eq!(pending(id), None);
        assert!(!waits_beside_mail(id));
        // The same certificate on another server is another question.
        note(id, Part::Mail, issue("mail.example"));
        let typed = name(&issue("typed.example"));
        assert_eq!(named(id, &typed), Some(issue("typed.example")));
        clear(id);
        assert_eq!(named(id, &typed), None);
    }
}
