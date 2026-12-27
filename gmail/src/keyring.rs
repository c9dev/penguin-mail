//! The system's own password store: Secret Service on Linux, the keychain
//! on macOS and the Credential Manager on Windows.

use std::sync::{Mutex, PoisonError};

pub use keyring_core::{Entry, Error};

/// The secret kept for `user` under `service`. The first call connects to
/// the store; after a failure the next call tries again.
pub fn entry(service: &str, user: &str) -> Result<Entry, Error> {
    // Accounts start side by side. Two stores would each ask the person to
    // unlock the same keyring.
    static OPENING: Mutex<()> = Mutex::new(());
    let _turn = OPENING.lock().unwrap_or_else(PoisonError::into_inner);
    if keyring_core::get_default_store().is_none() {
        #[cfg(target_os = "macos")]
        let store = apple_native_keyring_store::keychain::Store::new()?;
        #[cfg(windows)]
        let store = windows_native_keyring_store::Store::new()?;
        #[cfg(not(any(target_os = "macos", windows)))]
        let store = connect()?;
        keyring_core::set_default_store(store);
    }
    Entry::new(service, user)
}

/// Connects from a thread outside tokio. Inside a runtime, zbus would run
/// the connection there: it would end with that runtime, and a call made
/// straight from async code would hang.
#[cfg(not(any(target_os = "macos", windows)))]
fn connect() -> Result<std::sync::Arc<zbus_secret_service_keyring_store::Store>, Error> {
    std::thread::spawn(zbus_secret_service_keyring_store::Store::new)
        .join()
        .unwrap_or_else(|_| Err(Error::NoDefaultStore))
}
