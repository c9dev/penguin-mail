//! Checking that a release's `SHA256SUMS` comes from the project's own key,
//! and a download against those sums. GTK asks gpgv; a Mac has none, so
//! [`signed`] reads the one kind of signature the release workflow makes:
//! OpenPGP version 4, Ed25519, over the file's bytes.

use std::path::Path;

use base64::Engine;
use mailrs_domain::translate::{fill, gettext};
use sha2::{Digest, Sha256, Sha512};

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
        expected_sum(sums, file).ok_or_else(|| {
            fill(
                &gettext("This release has no checksum for {file}."),
                &[("file", file)],
            )
        })?;
    let bytes = std::fs::read(path).map_err(|err| {
        fill(
            &gettext("Could not read the download: {reason}"),
            &[("reason", &err.to_string())],
        )
    })?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual == expected {
        Ok(actual)
    } else {
        Err(fill(
            &gettext("{file} does not match its checksum."),
            &[("file", file)],
        ))
    }
}

/// Whether the armored `signature` is `keyring`'s first key's over exactly
/// `sums`. Anything this does not know, from another algorithm to an extra
/// byte, is a no.
pub fn signed(sums: &[u8], signature: &str, keyring: &[u8]) -> bool {
    check(sums, signature, keyring).is_some()
}

/// `None` for every way a signature can fail to be good.
fn check(sums: &[u8], signature: &str, keyring: &[u8]) -> Option<()> {
    let key = ed25519_key(keyring)?;
    let binary = dearmor(signature)?;
    let (2, body, []) = packet(&binary)? else {
        return None;
    };
    // Version 4, a signature over a binary file, EdDSA.
    let [4, 0, 22, hash, rest @ ..] = body else {
        return None;
    };
    let (hashed, rest) = counted(rest)?;
    if !known_marks(hashed)? {
        return None;
    }
    // What stands outside the signed part, such as the key's short name, is
    // a hint and decides nothing.
    let (_, rest) = counted(rest)?;
    let (_, rest) = rest.split_at_checked(2)?;
    let (r, rest) = number(rest)?;
    let (s, []) = number(rest)? else {
        return None;
    };
    let covered = &body[..6 + hashed.len()];
    let mut end = vec![4, 0xff];
    end.extend_from_slice(&u32::try_from(covered.len()).ok()?.to_be_bytes());
    let digest = match hash {
        8 => digest::<Sha256>(&[sums, covered, &end]),
        10 => digest::<Sha512>(&[sums, covered, &end]),
        _ => return None,
    };
    let both = [r, s].concat();
    aws_lc_rs::signature::UnparsedPublicKey::new(&aws_lc_rs::signature::ED25519, key)
        .verify(&digest, &both)
        .ok()
}

fn digest<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
    let mut hash = D::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().to_vec()
}

/// The bytes inside `-----BEGIN PGP SIGNATURE-----`.
fn dearmor(text: &str) -> Option<Vec<u8>> {
    let inside = text
        .split_once("-----BEGIN PGP SIGNATURE-----")?
        .1
        .split_once("-----END PGP SIGNATURE-----")?
        .0;
    // Headers such as `Version:` end at the first empty line, and a line
    // that starts with `=` is a checksum the signature makes needless.
    let encoded: String = inside
        .lines()
        .skip(1)
        .skip_while(|line| !line.trim().is_empty())
        .map(str::trim)
        .filter(|line| !line.starts_with('='))
        .collect();
    base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()
}

/// The first packet of `bytes`: its kind, its body, and what follows. Only
/// the old header with a length of one or two bytes, which is what gpg
/// writes for a key and a signature.
fn packet(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let (&head, rest) = bytes.split_first()?;
    if head & 0xc0 != 0x80 {
        return None;
    }
    let (len, rest) = match head & 3 {
        0 => (usize::from(*rest.first()?), &rest[1..]),
        1 => {
            let (len, rest) = rest.split_first_chunk::<2>()?;
            (usize::from(u16::from_be_bytes(*len)), rest)
        }
        _ => return None,
    };
    let (body, rest) = rest.split_at_checked(len)?;
    Some(((head >> 2) & 15, body, rest))
}

/// The bytes a two-byte count announces, and what follows them.
fn counted(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (len, rest) = bytes.split_first_chunk::<2>()?;
    rest.split_at_checked(usize::from(u16::from_be_bytes(*len)))
}

/// One half of the signature, 32 bytes with the zeros its count of bits
/// left out.
fn number(bytes: &[u8]) -> Option<([u8; 32], &[u8])> {
    let (bits, rest) = bytes.split_first_chunk::<2>()?;
    let bits = u32::from(u16::from_be_bytes(*bits));
    let (value, rest) = rest.split_at_checked(bits.div_ceil(8) as usize)?;
    // The count is exact, so one signature has one spelling.
    if bits != value.len() as u32 * 8 - value.first()?.leading_zeros() {
        return None;
    }
    let mut out = [0; 32];
    out.get_mut(32usize.checked_sub(value.len())?..)?
        .copy_from_slice(value);
    Some((out, rest))
}

/// Whether the signed marks hold nothing that could take the signature
/// back: an expiry, or one marked critical that is not known here.
fn known_marks(mut marks: &[u8]) -> Option<bool> {
    const EXPIRES: u8 = 3;
    // When it was made, and by which key, short and in full.
    const KNOWN: [u8; 3] = [2, 16, 33];
    while let Some((&len, rest)) = marks.split_first() {
        // Longer marks have a longer count, and gpg writes none here.
        if len == 0 || len >= 192 {
            return None;
        }
        let (mark, rest) = rest.split_at_checked(usize::from(len))?;
        let (critical, kind) = (mark[0] & 0x80 != 0, mark[0] & 0x7f);
        if kind == EXPIRES || (critical && !KNOWN.contains(&kind)) {
            return Some(false);
        }
        marks = rest;
    }
    Some(true)
}

/// The keyring's first key, when it is an Ed25519 one.
fn ed25519_key(keyring: &[u8]) -> Option<&[u8]> {
    const CURVE: [u8; 10] = [9, 0x2b, 6, 1, 4, 1, 0xda, 0x47, 0x0f, 1];
    let (6, body, _) = packet(keyring)? else {
        return None;
    };
    // Version 4, four bytes of date, EdDSA.
    let [4, _, _, _, _, 22, rest @ ..] = body else {
        return None;
    };
    // The point is 263 bits: 0x40 and its 32 bytes.
    let point = rest.strip_prefix(&CURVE)?.strip_prefix(&[1, 7, 0x40])?;
    (point.len() == 32).then_some(point)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sums of release 1.1.3 and their signature, as GitHub has them.
    const SUMS: &str = include_str!("testdata/SHA256SUMS");
    const SIGNATURE: &str = include_str!("testdata/SHA256SUMS.asc");

    fn armor(bytes: &[u8]) -> String {
        let body = base64::engine::general_purpose::STANDARD.encode(bytes);
        format!("-----BEGIN PGP SIGNATURE-----\n\n{body}\n-----END PGP SIGNATURE-----\n")
    }

    #[test]
    fn a_real_releases_signature_is_good() {
        assert!(signed(SUMS.as_bytes(), SIGNATURE, RELEASE_KEY));
        let headed = SIGNATURE.replacen("-----\n", "-----\nVersion: GnuPG\n", 1);
        assert!(signed(SUMS.as_bytes(), &headed, RELEASE_KEY));
        assert!(signed(
            SUMS.as_bytes(),
            &armor(&dearmor(SIGNATURE).unwrap()),
            RELEASE_KEY
        ));
    }

    #[test]
    fn changed_sums_are_refused() {
        assert!(!signed(
            SUMS.replacen('a', "b", 1).as_bytes(),
            SIGNATURE,
            RELEASE_KEY
        ));
        assert!(!signed(
            format!("{SUMS}\n").as_bytes(),
            SIGNATURE,
            RELEASE_KEY
        ));
        assert!(!signed(b"", SIGNATURE, RELEASE_KEY));
    }

    #[test]
    fn another_key_is_refused() {
        let mut other = RELEASE_KEY.to_vec();
        // The last byte of the first packet, which ends the key itself.
        other[52] ^= 1;
        assert!(!signed(SUMS.as_bytes(), SIGNATURE, &other));
    }

    #[test]
    fn no_changed_shortened_or_lengthened_signature_passes() {
        let good = dearmor(SIGNATURE).unwrap();
        // The unsigned hint: a mark of 9 bytes with its count, then the two
        // bytes of the digest a reader may compare early.
        let hint = 2 + 6 + 29..2 + 6 + 29 + 2 + 10 + 2;
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 1;
            let passes = signed(SUMS.as_bytes(), &armor(&bad), RELEASE_KEY);
            assert!(!passes || hint.contains(&at), "byte {at}");
            assert!(!signed(
                SUMS.as_bytes(),
                &armor(&good[..at]),
                RELEASE_KEY
            ));
        }
        let twice = [good.clone(), good].concat();
        assert!(!signed(SUMS.as_bytes(), &armor(&twice), RELEASE_KEY));
        for none in ["", "hello", "-----BEGIN PGP SIGNATURE-----"] {
            assert!(!signed(SUMS.as_bytes(), none, RELEASE_KEY));
        }
    }

    #[test]
    fn an_expiry_or_an_unknown_critical_mark_is_refused() {
        assert_eq!(known_marks(&[5, 2, 0, 0, 0, 0]), Some(true));
        assert_eq!(known_marks(&[5, 3, 0, 0, 0, 1]), Some(false));
        assert_eq!(known_marks(&[2, 20, 0]), Some(true));
        assert_eq!(known_marks(&[2, 0x80 | 20, 0]), Some(false));
        assert_eq!(known_marks(&[9, 2, 0]), None);
    }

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
