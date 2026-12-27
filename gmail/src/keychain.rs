//! Telling a keychain that said no from one that failed.

use crate::keyring;

/// Whether the keychain refused to give the item up: the person clicked
/// Deny (`errSecUserCanceled`, -128), or the item belongs to the other
/// Penguin Mail app and its owner declined (`errSecAuthFailed`, -25293).
/// Asking again would show the same prompt every few minutes, so a caller
/// asks the person to sign in again instead. Only macOS refuses this way;
/// the other platforms report nothing as refused.
pub fn refused(err: &keyring::Error) -> bool {
    #[cfg(target_os = "macos")]
    if let keyring::Error::PlatformFailure(inner) = err {
        return inner
            .downcast_ref::<security_framework::base::Error>()
            .is_some_and(|inner| matches!(inner.code(), -128 | -25293));
    }
    let _ = err;
    false
}

#[cfg(test)]
mod tests {
    use super::refused;
    use crate::keyring;

    #[cfg(target_os = "macos")]
    fn failure(code: i32) -> keyring::Error {
        keyring::Error::PlatformFailure(Box::new(security_framework::base::Error::from_code(
            code,
        )))
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_canceled_or_refused_keychain_read_counts_as_refused() {
        // errSecUserCanceled: the person clicked Deny.
        assert!(refused(&failure(-128)));
        // errSecAuthFailed: the item belongs to the other app and its
        // owner declined.
        assert!(refused(&failure(-25293)));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn other_keychain_failures_do_not_count_as_refused() {
        // errSecInteractionNotAllowed: locked, with no way to ask.
        assert!(!refused(&failure(-25308)));
        assert!(!refused(&keyring::Error::NoEntry));
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn nothing_counts_as_refused_off_a_mac() {
        assert!(!refused(&keyring::Error::NoEntry));
    }
}
