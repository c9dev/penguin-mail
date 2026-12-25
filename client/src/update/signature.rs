//! The key a release's `SHA256SUMS` is signed with, and a download checked
//! against those sums.

use std::path::Path;

use mailrs_domain::translate::gettext;
use sha2::{Digest, Sha256};

/// The key that signs each release's `SHA256SUMS`, which also signs the apt
/// and dnf repositories, as the binary keyring gpgv reads.
pub const RELEASE_KEY: &[u8] =
    include_bytes!("../../../packaging/apt/penguin-mail-archive-keyring.gpg");

/// Why a release without a signature is refused.
pub fn unsigned_words() -> String {
    gettext("This release has no signature, so Penguin Mail will not install it.")
}

/// Why a release somebody else signed is refused.
pub fn not_ours_words() -> String {
    gettext(
        "This release is not signed with Penguin Mail's key, so Penguin Mail will not install it.",
    )
}

/// The checksum `SHA256SUMS` gives for one file, in `sha256sum`'s format.
pub fn expected_sum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, name) = line.split_once(char::is_whitespace)?;
        (name.trim_start_matches([' ', '*']) == file).then(|| sum.to_lowercase())
    })
}

/// Refuses a download whose bytes do not hash to what the release lists,
/// and gives back the hash it matched, which the root side checks again.
pub fn verify(path: &Path, sums: &str, file: &str) -> Result<String, String> {
    let expected =
        expected_sum(sums, file).ok_or_else(|| format!("SHA256SUMS does not list {file}"))?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual == expected {
        Ok(actual)
    } else {
        Err(format!("{file} does not match its checksum"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sums_file_names_each_file_once() {
        let sums = "AA11  penguin-mail_0.2.0_amd64.deb\nbb22 *penguin-mail-0.2.0-x86_64.tar.gz\n";
        assert_eq!(
            expected_sum(sums, "penguin-mail-0.2.0-x86_64.tar.gz").as_deref(),
            Some("bb22")
        );
        assert_eq!(
            expected_sum(sums, "penguin-mail_0.2.0_amd64.deb").as_deref(),
            Some("aa11")
        );
        assert_eq!(expected_sum(sums, "other"), None);
    }

    #[test]
    fn a_download_that_does_not_match_its_sum_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pkg");
        std::fs::write(&file, b"hello").unwrap();
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  pkg\n";
        assert!(verify(&file, good, "pkg").is_ok());
        assert!(verify(&file, &good.replace("2cf2", "0000"), "pkg").is_err());
        assert!(verify(&file, good, "missing").is_err());
    }
}
