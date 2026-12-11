//! The certificate each account's last failed connection showed, kept for
//! the "Review Certificate" button. Only the newest per account, and only
//! in memory: a restart connects again and finds it again.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use mailrs_domain::AccountId;
use mailrs_tls::CertIssue;

static PENDING: Mutex<Option<HashMap<AccountId, Arc<CertIssue>>>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut HashMap<AccountId, Arc<CertIssue>>) -> T) -> T {
    f(PENDING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get_or_insert_with(HashMap::new))
}

/// Remembers `issue` as what `account` waits for the person to review.
pub fn note(account: AccountId, issue: Arc<CertIssue>) {
    with(|all| all.insert(account, issue));
}

/// The certificate `account` waits on, if any.
pub fn pending(account: AccountId) -> Option<Arc<CertIssue>> {
    with(|all| all.get(&account).cloned())
}

/// Forgets what `account` waited on.
pub fn clear(account: AccountId) {
    with(|all| all.remove(&account));
}
