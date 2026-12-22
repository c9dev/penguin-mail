//! OpenPGP in the app: which call a message needs, what comes back when
//! gpg has run, and which recipients stand between a draft and encryption.
//!
//! It is one of the two adapters over `protection`, `smime` being the
//! other. It turns what gpg said into a [`Found`] in the words both
//! standards share, and `protection::read` alone turns that into the card
//! and the body, so a reader never has to know which standard a message
//! arrived under. `mailrs_pgp` runs gpg and `ui::pgp` draws the answer.
//! Every call below blocks, so the window hands them to `Core::gpg` rather
//! than running them itself.

use std::process::Command;

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{MessageBody, Protection};
use mailrs_mime::charset::decode_charset;
use mailrs_pgp::{Pgp, PgpError, Recipient, Signature, Trust, Verdict, inline};

use crate::protection::{
    self, Found, Named, Part, Read, Refusal, Signed, Signer, Standard, Vouched,
};

/// Which call of the engine one message needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opening {
    /// `Pgp::verify`, over the first part of a `multipart/signed`.
    Verify,
    /// `Pgp::decrypt`, over the ciphertext of a `multipart/encrypted`.
    Decrypt,
    /// `Pgp::open_inline`, over armor written into the text.
    Inline,
}

/// Which call `body` needs before it is drawn, in the order RFC 3156 reads
/// a message: the wrapper first, and the text only when there is none.
pub fn opening(body: &MessageBody) -> Option<Opening> {
    match body.protection {
        Some(Protection::Signed) => Some(Opening::Verify),
        Some(Protection::Encrypted) => Some(Opening::Decrypt),
        // S/MIME is the other engine's work, and `protection::engine` is
        // where a message goes to find out which of the two it needs.
        Some(_) => None,
        None => inline::armor(body.text.as_deref()?).map(|_| Opening::Inline),
    }
}

/// Runs the call `opening` asks for and says what the window should show.
///
/// `raw` is the message as it arrived, from `format=raw`, which is the one
/// copy whose bytes a signature still covers. Every branch has an answer,
/// including the ones where gpg refused, so the card never goes blank.
pub fn read(pgp: &Pgp, opening: Opening, raw: &[u8], body: &MessageBody) -> Read {
    protection::read(
        Standard::Pgp,
        open(pgp, opening, raw, body),
        body,
        protection::from_address(raw).as_deref(),
    )
}

/// What gpg found in the message, before anything is worded.
pub fn open(pgp: &Pgp, opening: Opening, raw: &[u8], body: &MessageBody) -> Result<Found, Refusal> {
    match opening {
        Opening::Verify => {
            let (part, signature) = protection::wrapper_parts(raw).ok_or(Refusal::Unreadable)?;
            let found = pgp.verify(part, signature).map_err(refusal)?;
            Ok(Found {
                encrypted: false,
                signatures: found.iter().map(signed).collect(),
                part: Part::Entity(part.to_vec()),
            })
        }
        Opening::Decrypt => {
            let (_, ciphertext) = protection::wrapper_parts(raw).ok_or(Refusal::Unreadable)?;
            let opened = pgp.decrypt(ciphertext).map_err(refusal)?;
            // RFC 3156 section 6.1 signs first and encrypts after, so what
            // came out is a `multipart/signed` entity of its own, and its
            // signature is the one inside the encryption.
            let inside = signed_inside(&opened.part)
                .then(|| protection::wrapper_parts(&opened.part))
                .flatten()
                .and_then(|(covered, signature)| {
                    let found = pgp.verify(covered, signature).ok()?;
                    Some((covered.to_vec(), found))
                });
            let (part, signatures) = match inside {
                Some((covered, found)) => (covered, found),
                None => (opened.part, opened.signatures),
            };
            Ok(Found {
                encrypted: opened.encrypted,
                signatures: signatures.iter().map(signed).collect(),
                part: Part::Entity(part),
            })
        }
        Opening::Inline => {
            let text = body.text.as_deref().unwrap_or_default();
            let opened = pgp.open_inline(text).map_err(refusal)?;
            Ok(Found {
                // Only what gpg decrypted was encrypted: clearsigned text
                // never was, and armor that holds a signed message was not.
                encrypted: opened.encrypted,
                signatures: opened.signatures.iter().map(signed).collect(),
                // The armor said nothing about a character set, so these
                // bytes are read the way a body with no charset is. Text
                // that is UTF-8 already becomes the string without a copy.
                part: Part::Text(
                    String::from_utf8(opened.text)
                        .unwrap_or_else(|err| decode_charset(err.as_bytes(), None)),
                ),
            })
        }
    }
}

/// Whether `part` is a `multipart/signed` entity under OpenPGP.
fn signed_inside(part: &[u8]) -> bool {
    let Some(blank) = protection::find(part, b"\r\n\r\n") else {
        return false;
    };
    let Some(content_type) = protection::unfolded(&part[..blank], "content-type") else {
        return false;
    };
    content_type
        .split(';')
        .next()
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("multipart/signed"))
        && protection::param(&content_type, "protocol")
            .is_some_and(|protocol| protocol.eq_ignore_ascii_case("application/pgp-signature"))
}

/// What gpg says it is, for Preferences. The version is the last word of
/// its first line, as in `gpg (GnuPG) 2.4.8`.
pub fn version(pgp: &Pgp) -> Option<String> {
    let mut command = Command::new(pgp.program());
    mailrs_pgp::gnupg::hide_console(&mut command);
    let run = command.arg("--version").output().ok()?;
    protection::version_of(&String::from_utf8_lossy(&run.stdout))
}

/// Why this draft cannot be encrypted under OpenPGP, for the Encrypt
/// button to say. `None` means every recipient has a key, a blind copy's
/// included: gpg leaves that one's key id out of the message.
pub fn cannot_encrypt(held: &[Recipient]) -> Option<String> {
    if held.is_empty() {
        return Some(gettext("Add a recipient whose key gpg holds."));
    }
    let missing: Vec<&str> = held
        .iter()
        .filter(|recipient| recipient.key.is_none())
        .map(|recipient| recipient.address.as_str())
        .collect();
    (!missing.is_empty()).then(|| {
        fill(
            &gettext("gpg holds no key for {addresses}."),
            &[("addresses", &protection::listed(&missing))],
        )
    })
}

/// What Preferences says about the addresses this person sends from:
/// which of them gpg holds a key for, and which it holds nothing for.
pub fn own_keys(held: &[Recipient]) -> String {
    let addresses = |wanted: bool| -> Vec<&str> {
        held.iter()
            .filter(|recipient| recipient.key.is_some() == wanted)
            .map(|recipient| recipient.address.as_str())
            .collect()
    };
    let (mine, missing) = (addresses(true), addresses(false));
    match (mine.as_slice(), missing.as_slice()) {
        ([], _) => gettext("gpg holds no key for any of the addresses you send from."),
        (mine, []) => fill(
            &gettext("gpg holds a key for {addresses}."),
            &[("addresses", &protection::joined(mine))],
        ),
        (mine, missing) => fill(
            &gettext("gpg holds a key for {addresses}, and none for {without}."),
            &[
                ("addresses", &protection::joined(mine)),
                ("without", &protection::joined(missing)),
            ],
        ),
    }
}

/// gpg's answer about a signature, in the words both standards share.
fn signed(signature: &Signature) -> Signed {
    Signed {
        verdict: match signature.verdict {
            Verdict::Good => protection::Verdict::Good,
            Verdict::Bad => protection::Verdict::Bad,
            Verdict::ExpiredKey => protection::Verdict::KeyExpired,
            Verdict::RevokedKey => protection::Verdict::KeyRevoked,
            Verdict::Expired => protection::Verdict::SignatureExpired,
            Verdict::NoKey => protection::Verdict::NoKey,
            Verdict::Unchecked => protection::Verdict::Unchecked,
        },
        signer: signer(signature),
        vouched: vouched(signature.trust),
    }
}

/// Who signed: the name out of the user id gpg reported, and every address
/// on the key, each with the validity gpg gives that user id. A key gpg
/// listed no names for falls back to the one user id in the status line,
/// vouched for as far as the key is.
fn signer(signature: &Signature) -> Signer {
    let key = signature.key_id.clone();
    let reported = signature.signer.as_deref().map(split_user_id);
    let mut addresses: Vec<Named> = signature
        .user_ids
        .iter()
        .filter_map(|named| {
            let (_, address) = split_user_id(&named.user_id);
            Some(Named {
                address: address?,
                vouched: vouched(named.trust),
            })
        })
        .collect();
    if addresses.is_empty()
        && let Some((_, Some(address))) = &reported
    {
        addresses.push(Named {
            address: address.clone(),
            vouched: vouched(signature.trust),
        });
    }
    Signer {
        name: reported.and_then(|(name, _)| name),
        addresses,
        key,
    }
}

/// The name and the address out of a user id, which reads
/// `Ada Lovelace <ada@example.com>`, a bare address, or a bare name.
fn split_user_id(uid: &str) -> (Option<String>, Option<String>) {
    let uid = uid.trim();
    if let Some((name, rest)) = uid.rsplit_once('<')
        && let Some(address) = rest.strip_suffix('>')
    {
        let name = name.trim();
        return (
            (!name.is_empty()).then(|| name.to_string()),
            Some(address.trim().to_string()),
        );
    }
    match uid.contains('@') {
        true => (None, Some(uid.to_string())),
        false => ((!uid.is_empty()).then(|| uid.to_string()), None),
    }
}

/// How far gpg's trust database vouches, in the words both standards share.
fn vouched(trust: Trust) -> Vouched {
    match trust {
        Trust::Ultimate => Vouched::Own,
        Trust::Full => Vouched::Yes,
        Trust::Marginal => Vouched::Partly,
        Trust::Unknown => Vouched::Nobody,
        Trust::Never => Vouched::Never,
    }
}

/// Why gpg would not answer, in the words both standards share.
fn refusal(err: PgpError) -> Refusal {
    match err {
        PgpError::NotForYou => Refusal::NotForYou,
        PgpError::NotPgp => Refusal::Unreadable,
        PgpError::TooLarge => Refusal::TooLarge,
        other => Refusal::Failed(explain(&other)),
    }
}

/// What went wrong with gpg, in the reader's language. `mailrs_pgp` words
/// its errors for a log; anything the window shows goes through here.
pub fn explain(err: &PgpError) -> String {
    match err {
        PgpError::NoGpg => {
            gettext("This computer has no gpg. Install GnuPG to read or send OpenPGP mail.")
        }
        PgpError::CannotRun { program, reason } => fill(
            &gettext("Could not run {program}: {reason}"),
            &[("program", program), ("reason", reason)],
        ),
        PgpError::Temp(reason) => fill(
            &gettext("Could not write a temporary file: {reason}"),
            &[("reason", reason)],
        ),
        PgpError::NotForYou => {
            gettext("This message is encrypted to a key this computer does not hold.")
        }
        PgpError::CannotSign(address) => fill(
            &gettext("gpg holds no secret key to sign as {address}."),
            &[("address", address)],
        ),
        PgpError::NoKeyFor(address) => fill(
            &gettext("gpg holds no key it can encrypt to for {address}."),
            &[("address", address)],
        ),
        PgpError::NotPgp => gettext("This text holds no OpenPGP block."),
        PgpError::NotAKey => gettext("This file holds no OpenPGP key."),
        PgpError::TooLarge => gettext("This message is too large to open."),
        PgpError::Gpg(reason) => fill(&gettext("gpg failed: {reason}"), &[("reason", reason)]),
    }
}

#[cfg(test)]
mod tests {
    use std::process::Stdio;

    use mailrs_pgp::Key;

    use super::*;
    use crate::protection::tampered::{as_gmail_read_it, with_unsigned_part};
    use crate::protection::{Mark, Tone};

    /// A GnuPG home under a temp directory, with one key in it. It touches
    /// no keyring of whoever runs the tests, and the round trips below say
    /// so and stop when this computer has no gpg.
    struct Home {
        dir: tempfile::TempDir,
        pgp: Pgp,
        address: String,
    }

    impl Home {
        fn new() -> Option<Home> {
            let Ok(pgp) = Pgp::find() else {
                eprintln!("skipping: no gpg on PATH, so the round trips cannot run");
                require_crypto();
                return None;
            };
            let dir = tempfile::tempdir().expect("a temp directory");
            permit_owner_only(dir.path());
            // gpg-agent asks the person things through a pinentry window,
            // and a test must never put one on somebody's screen. A
            // pinentry that cannot run is a pinentry that cannot
            // interrupt: the agent gets an error instead.
            std::fs::write(
                dir.path().join("gpg-agent.conf"),
                "pinentry-program /bin/false\n",
            )
            .expect("write");
            let address = "ada@example.test";
            let made = Command::new(pgp.program())
                .args(["--batch", "--no-tty", "--homedir"])
                .arg(dir.path())
                .args([
                    "--passphrase",
                    "",
                    "--quick-generate-key",
                    &format!("Ada Lovelace <{address}>"),
                    "future-default",
                    "default",
                    "0",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("gpg runs");
            assert!(made.success(), "gpg could not generate a test key");
            Some(Home {
                pgp: pgp.with_home(dir.path()),
                dir,
                address: address.to_string(),
            })
        }

        /// The message a send would put on the wire: the headers of the
        /// message, then the entity the engine handed back, byte for byte.
        fn message(&self, entity: &[u8]) -> Vec<u8> {
            let mut raw = format!(
                "From: Ada Lovelace <{0}>\r\nTo: Ada Lovelace <{0}>\r\n\
                 Subject: Six\r\nMIME-Version: 1.0\r\n",
                self.address
            )
            .into_bytes();
            raw.extend_from_slice(entity);
            raw
        }

        /// `text` with the home's signature under it, as a mail client
        /// that writes inline PGP sends it.
        fn clearsign(&self, text: &str) -> String {
            self.signed_with("--clearsign", text)
        }

        /// `text` signed and armored, with no encryption: its armor reads
        /// `BEGIN PGP MESSAGE`, like an encrypted message's.
        fn sign_only(&self, text: &str) -> String {
            self.signed_with("--sign", text)
        }

        fn signed_with(&self, mode: &str, text: &str) -> String {
            use std::io::Write;
            let mut child = Command::new(self.pgp.program())
                .args(["--batch", "--no-tty", "--homedir"])
                .arg(self.dir.path())
                .args([mode, "--armor", "--local-user", &self.address])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("gpg runs");
            child
                .stdin
                .take()
                .expect("stdin")
                .write_all(text.as_bytes())
                .expect("write");
            let out = child.wait_with_output().expect("gpg runs");
            assert!(out.status.success(), "gpg could not clearsign");
            String::from_utf8(out.stdout).expect("armor is text")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            // The agent gpg started holds sockets under the temp directory.
            let _ = Command::new("gpgconf")
                .arg("--homedir")
                .arg(self.dir.path())
                .args(["--kill", "gpg-agent"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }

    #[cfg(unix)]
    fn permit_owner_only(path: &std::path::Path) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    }

    #[cfg(not(unix))]
    fn permit_owner_only(_path: &std::path::Path) {}

    fn body(text: &str) -> MessageBody {
        MessageBody {
            text: Some(text.to_string()),
            ..MessageBody::default()
        }
    }

    fn signature(verdict: Verdict, trust: Trust) -> Signature {
        Signature {
            verdict,
            signer: Some("Ada Lovelace <ada@example.test>".into()),
            fingerprint: Some("F".repeat(40)),
            key_id: Some("1234567890ABCDEF".into()),
            trust,
            user_ids: Vec::new(),
        }
    }

    fn recipient(address: &str, key: bool) -> Recipient {
        Recipient {
            address: address.to_string(),
            key: key.then(|| Key {
                fingerprint: "F".repeat(40),
                user_id: format!("<{address}>"),
                trust: Trust::Unknown,
            }),
        }
    }

    #[test]
    fn the_wrapper_decides_which_call_a_message_needs() {
        let signed = MessageBody {
            protection: Some(Protection::Signed),
            ..body("Meet at six.")
        };
        let encrypted = MessageBody {
            protection: Some(Protection::Encrypted),
            ..MessageBody::default()
        };
        assert_eq!(opening(&signed), Some(Opening::Verify));
        assert_eq!(opening(&encrypted), Some(Opening::Decrypt));
    }

    #[test]
    fn armor_in_the_text_needs_opening_too() {
        let armored = body(
            "Sent from my telephone\n-----BEGIN PGP MESSAGE-----\nwcBM\n-----END PGP MESSAGE-----\n",
        );
        assert_eq!(opening(&armored), Some(Opening::Inline));
    }

    #[test]
    fn a_plain_message_needs_nothing() {
        assert_eq!(opening(&body("Meet at six.")), None);
        assert_eq!(opening(&MessageBody::default()), None);
    }

    /// The card for a message that arrived in the clear with `signature`
    /// over it, through the one function both standards answer through.
    fn mark(signature: &Signature) -> Mark {
        protection::read(
            Standard::Pgp,
            Ok(Found {
                encrypted: false,
                signatures: vec![signed(signature)],
                part: Part::Text("Meet at six.".into()),
            }),
            &MessageBody::default(),
            Some("ada@example.test"),
        )
        .mark
    }

    /// The card for a message that arrived encrypted, with `signature`
    /// inside it when it carried one.
    fn sealed(signature: Option<&Signature>) -> Mark {
        protection::read(
            Standard::Pgp,
            Ok(Found {
                encrypted: true,
                signatures: signature.map(signed).into_iter().collect(),
                part: Part::Text("Meet at six.".into()),
            }),
            &MessageBody::default(),
            Some("ada@example.test"),
        )
        .mark
    }

    #[test]
    fn a_good_signature_names_the_signer_and_how_far_the_key_is_trusted() {
        let mark = mark(&signature(Verdict::Good, Trust::Unknown));
        assert_eq!(mark.title, "Signed by Ada Lovelace <ada@example.test>");
        assert_eq!(
            mark.detail.as_deref(),
            Some("Nobody has vouched for this key, so it names no one.")
        );
        // The good tone says who wrote this, and a key nobody vouched for
        // names nobody.
        assert_eq!(mark.tone, Tone::Unchecked);

        let vouched = self::mark(&signature(Verdict::Good, Trust::Full));
        assert_eq!(
            vouched.detail.as_deref(),
            Some("You have vouched for this key.")
        );
        assert_eq!(vouched.tone, Tone::Good);
    }

    #[test]
    fn a_bad_signature_says_so_plainly() {
        let mark = mark(&signature(Verdict::Bad, Trust::Full));
        assert_eq!(mark.title, "This message changed after it was signed");
        assert_eq!(mark.tone, Tone::Bad);
    }

    #[test]
    fn a_key_we_do_not_hold_is_its_own_answer() {
        let unknown = Signature {
            signer: None,
            ..signature(Verdict::NoKey, Trust::Unknown)
        };
        let mark = mark(&unknown);
        assert_eq!(mark.title, "Signed by a key this computer does not hold");
        assert!(
            mark.detail
                .as_deref()
                .is_some_and(|detail| detail.contains("1234567890ABCDEF")),
            "{mark:?}"
        );
        assert_eq!(mark.tone, Tone::Unchecked);
    }

    #[test]
    fn an_encrypted_message_says_it_arrived_that_way() {
        let alone = sealed(None);
        assert_eq!(alone.title, "This message arrived encrypted");
        assert_eq!(alone.tone, Tone::Unchecked);

        let inside = sealed(Some(&signature(Verdict::Good, Trust::Ultimate)));
        assert_eq!(
            inside.title,
            "Encrypted, and signed by Ada Lovelace <ada@example.test>"
        );
        assert_eq!(inside.tone, Tone::Good);

        let broken = sealed(Some(&signature(Verdict::Bad, Trust::Full)));
        assert_eq!(
            broken.title,
            "Encrypted. This message changed after it was signed"
        );
        assert_eq!(broken.tone, Tone::Bad);
    }

    #[test]
    fn a_user_id_gives_the_signer_a_name_and_an_address() {
        let named = signer(&signature(Verdict::Good, Trust::Full));
        assert_eq!(named.name.as_deref(), Some("Ada Lovelace"));
        assert_eq!(named.addresses[0].address, "ada@example.test");
        let bare = signer(&Signature {
            signer: Some("ada@example.test".into()),
            ..signature(Verdict::Good, Trust::Full)
        });
        assert_eq!(bare.name, None);
        assert_eq!(bare.addresses[0].address, "ada@example.test");
    }

    #[test]
    fn every_engine_error_has_words_a_person_reads() {
        let cases = [
            (PgpError::NoGpg, "GnuPG"),
            (
                PgpError::CannotRun {
                    program: "/usr/bin/gpg".into(),
                    reason: "busy".into(),
                },
                "busy",
            ),
            (PgpError::Temp("full".into()), "full"),
            (PgpError::NotForYou, "key"),
            (
                PgpError::CannotSign("ada@example.test".into()),
                "ada@example.test",
            ),
            (
                PgpError::NoKeyFor("bo@example.test".into()),
                "bo@example.test",
            ),
            (PgpError::NotPgp, "OpenPGP"),
            (PgpError::Gpg("bad armor".into()), "bad armor"),
        ];
        for (err, names) in cases {
            let said = explain(&err);
            assert!(said.contains(names), "{said}");
        }
        // The card says the same words.
        let mark = protection::read(
            Standard::Pgp,
            Err(refusal(PgpError::Gpg("bad armor".into()))),
            &MessageBody::default(),
            None,
        )
        .mark;
        assert_eq!(
            mark.detail,
            Some(explain(&PgpError::Gpg("bad armor".into())))
        );
    }

    /// Armor holding 80 MiB of zeros, stored without encryption and
    /// compressed to a few kilobytes. The zeros reach gpg through a pipe.
    fn expanding(home: &Home) -> String {
        let mut gpg = Command::new(home.pgp.program())
            .args(["--batch", "--no-tty", "--homedir"])
            .arg(home.dir.path())
            .args(["--store", "--compress-algo", "bzip2", "--armor"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("gpg runs");
        let mut stdin = gpg.stdin.take().expect("gpg's input");
        let writer = std::thread::spawn(move || {
            use std::io::Write;
            let zeros = vec![0u8; 1 << 20];
            for _ in 0..80 {
                stdin.write_all(&zeros).expect("gpg reads");
            }
        });
        let out = gpg.wait_with_output().expect("gpg ends");
        writer.join().expect("the writer ends");
        assert!(out.status.success(), "gpg could not store the zeros");
        String::from_utf8(out.stdout).expect("armor is ascii")
    }

    #[test]
    fn armor_that_opens_to_more_than_the_cap_shows_a_card_and_no_body() {
        let Some(home) = Home::new() else {
            return;
        };
        let body = MessageBody {
            text: Some(format!("Hello\n{}", expanding(&home))),
            ..MessageBody::default()
        };

        let read = read(&home.pgp, Opening::Inline, b"", &body);

        assert_eq!(read.mark.title, "This message is too large to open");
        assert!(
            read.mark
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("64 MB")),
            "{:?}",
            read.mark.detail
        );
        assert_eq!(read.mark.tone, Tone::Unchecked);
        assert!(read.body.is_none());
        assert!(explain(&PgpError::TooLarge).contains("too large"));
    }

    #[test]
    fn a_message_for_somebody_else_says_so_where_the_message_would_be() {
        let mark = protection::read(
            Standard::Pgp,
            Err(refusal(PgpError::NotForYou)),
            &MessageBody::default(),
            None,
        )
        .mark;
        assert_eq!(
            mark.title,
            "This message is encrypted to a key you do not hold"
        );
        assert_eq!(mark.tone, Tone::Unchecked);
    }

    #[test]
    fn encryption_waits_until_every_recipient_has_a_key() {
        assert_eq!(
            cannot_encrypt(&[]).as_deref(),
            Some("Add a recipient whose key gpg holds.")
        );
        assert_eq!(cannot_encrypt(&[recipient("ada@example.test", true)]), None);
        assert_eq!(
            cannot_encrypt(&[
                recipient("ada@example.test", true),
                recipient("bo@example.test", false),
            ])
            .as_deref(),
            Some("gpg holds no key for bo@example.test.")
        );
    }

    #[test]
    fn every_recipient_without_a_key_is_named() {
        let missing = cannot_encrypt(&[
            recipient("ann@example.test", false),
            recipient("bo@example.test", false),
            recipient("cy@example.test", false),
        ]);
        assert_eq!(
            missing.as_deref(),
            Some("gpg holds no key for ann@example.test, bo@example.test or cy@example.test.")
        );
    }

    #[test]
    fn preferences_say_which_of_your_own_addresses_gpg_has_a_key_for() {
        assert_eq!(
            own_keys(&[recipient("ada@example.test", false)]),
            "gpg holds no key for any of the addresses you send from."
        );
        assert_eq!(
            own_keys(&[
                recipient("ada@example.test", true),
                recipient("work@example.test", true),
            ]),
            "gpg holds a key for ada@example.test and work@example.test."
        );
        assert_eq!(
            own_keys(&[
                recipient("ada@example.test", true),
                recipient("work@example.test", false),
            ]),
            "gpg holds a key for ada@example.test, and none for work@example.test."
        );
    }

    #[test]
    fn a_message_signed_by_the_engine_reads_back_as_signed_here() {
        let Some(home) = Home::new() else { return };
        let part = b"Content-Type: text/plain; charset=utf-8\r\n\r\nMeet at six.\r\n";
        let entity = home.pgp.sign(part, &home.address).expect("a signed body");
        let raw = home.message(&entity);

        let read = read(&home.pgp, Opening::Verify, &raw, &MessageBody::default());

        assert_eq!(read.mark.title, "Signed by Ada Lovelace <ada@example.test>");
        assert_eq!(read.mark.tone, Tone::Good);
        let shown = read.body.expect("the body is cut from what was signed");
        assert_eq!(shown.text.as_deref(), Some("Meet at six."));
    }

    #[test]
    fn a_part_nobody_signed_is_not_drawn_under_the_card() {
        let Some(home) = Home::new() else { return };
        let part = b"Content-Type: text/plain; charset=utf-8\r\n\r\nMeet at six.\r\n";
        let entity = home.pgp.sign(part, &home.address).expect("a signed body");
        let raw = home.message(&with_unsigned_part(&entity));

        let read = read(&home.pgp, Opening::Verify, &raw, &as_gmail_read_it());

        assert_eq!(read.mark.title, "Signed by Ada Lovelace <ada@example.test>");
        let shown = read.body.expect("the body is cut from what was signed");
        assert_eq!(shown.html, None, "{shown:?}");
        assert!(shown.attachments.is_empty(), "{shown:?}");
        assert!(
            shown
                .text
                .as_deref()
                .is_some_and(|text| text.starts_with("Meet at six.")),
            "{shown:?}"
        );
    }

    #[test]
    fn inline_armor_keeps_nothing_that_was_around_it() {
        let Some(home) = Home::new() else { return };
        let signed = home.clearsign("Meet at six.\n");
        let arrived = MessageBody {
            text: Some(format!("Mallory wrote this line.\n{signed}")),
            ..as_gmail_read_it()
        };

        let read = read(&home.pgp, Opening::Inline, &[], &arrived);

        let shown = read.body.expect("the text that was signed");
        assert_eq!(shown.html, None, "{shown:?}");
        assert!(shown.attachments.is_empty(), "{shown:?}");
        assert!(
            shown
                .text
                .as_deref()
                .is_some_and(|text| !text.contains("Mallory")),
            "{shown:?}"
        );
    }

    #[test]
    fn a_message_signed_and_then_encrypted_names_its_signer() {
        let Some(home) = Home::new() else { return };
        let part = b"Content-Type: text/plain; charset=utf-8\r\n\r\nMeet at six.\r\n";
        let signed = home.pgp.sign(part, &home.address).expect("a signed body");
        // RFC 3156 section 6.1: the signed entity, then encrypted with no
        // signature of the encryption's own.
        let entity = home
            .pgp
            .encrypt(
                &signed,
                &mailrs_pgp::Readers::named([home.address.clone()]),
                None,
            )
            .expect("an encrypted body");

        let read = read(
            &home.pgp,
            Opening::Decrypt,
            &home.message(&entity),
            &MessageBody::default(),
        );

        assert_eq!(
            read.mark.title,
            "Encrypted, and signed by Ada Lovelace <ada@example.test>"
        );
        assert_eq!(read.mark.tone, Tone::Good);
        let shown = read.body.expect("the part the signature covers");
        assert_eq!(shown.text.as_deref(), Some("Meet at six."));
    }

    #[test]
    fn signed_armor_in_the_text_is_not_called_encrypted() {
        let Some(home) = Home::new() else { return };
        let arrived = body(&home.sign_only("Meet at six.\n"));
        assert_eq!(opening(&arrived), Some(Opening::Inline));

        let read = read(&home.pgp, Opening::Inline, &home.message(b"\r\n"), &arrived);

        assert_eq!(read.mark.title, "Signed by Ada Lovelace <ada@example.test>");
        assert!(!read.sealed, "nothing was encrypted");
    }

    #[test]
    fn a_signed_message_in_an_encrypted_wrapper_is_not_called_encrypted() {
        let Some(home) = Home::new() else { return };
        let armor = home.sign_only("Content-Type: text/plain\r\n\r\nMeet at six.\r\n");
        let entity = format!(
            "Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"e\"\r\n\r\n\
             --e\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\
             --e\r\nContent-Type: application/octet-stream\r\n\r\n{armor}\r\n--e--\r\n"
        );

        let read = read(
            &home.pgp,
            Opening::Decrypt,
            &home.message(entity.as_bytes()),
            &MessageBody::default(),
        );

        assert_eq!(read.mark.title, "Signed by Ada Lovelace <ada@example.test>");
        assert!(!read.sealed, "nothing was encrypted");
        let shown = read.body.expect("the text that was signed");
        assert_eq!(shown.text.as_deref(), Some("Meet at six.\r\n"));
    }

    #[test]
    fn a_message_the_engine_encrypted_comes_back_readable() {
        let Some(home) = Home::new() else { return };
        let part = b"Content-Type: text/plain; charset=utf-8\r\n\r\nThe key is under the mat.\r\n";
        let entity = home
            .pgp
            .encrypt(
                part,
                &mailrs_pgp::Readers::named([home.address.clone()]),
                Some(&home.address),
            )
            .expect("an encrypted body");
        let raw = home.message(&entity);

        let read = read(&home.pgp, Opening::Decrypt, &raw, &MessageBody::default());

        assert_eq!(
            read.mark.title,
            "Encrypted, and signed by Ada Lovelace <ada@example.test>"
        );
        assert_eq!(read.mark.tone, Tone::Good);
        assert!(read.sealed);
        let inside = read.body.expect("the message that was inside");
        assert_eq!(
            inside.text.as_deref(),
            Some("The key is under the mat.\r\n")
        );
    }

    /// A draft addressed to the test key's own address, as the composer
    /// would hand it over.
    fn draft_to(home: &Home) -> crate::compose::Draft {
        let me = mailrs_domain::Address {
            name: Some("Ada Lovelace".into()),
            email: home.address.clone(),
        };
        let mut draft = crate::compose::Draft::new(1, me.clone());
        draft.to = vec![me];
        draft.subject = "Six".into();
        draft.markdown = "Meet at six.".into();
        draft
    }

    #[test]
    fn a_draft_signed_on_its_way_out_verifies_on_its_way_in() {
        let Some(home) = Home::new() else { return };
        let draft = draft_to(&home);
        let part = crate::compose::build_body_part(&draft).expect("a body part");
        let entity = home.pgp.sign(&part, &home.address).expect("a signed body");
        let raw =
            crate::compose::build_protected(&draft, 1_757_000_000, "<id@example.test>", entity)
                .expect("a message");

        let read = read(&home.pgp, Opening::Verify, &raw, &MessageBody::default());

        assert_eq!(read.mark.title, "Signed by Ada Lovelace <ada@example.test>");
        assert_eq!(read.mark.tone, Tone::Good, "{:?}", read.mark);
    }

    #[test]
    fn a_draft_encrypted_on_its_way_out_opens_on_its_way_in() {
        let Some(home) = Home::new() else { return };
        let draft = draft_to(&home);
        let part = crate::compose::build_body_part(&draft).expect("a body part");
        let entity = home
            .pgp
            .encrypt(
                &part,
                &mailrs_pgp::Readers::named([home.address.clone()]),
                Some(&home.address),
            )
            .expect("an encrypted body");
        let raw =
            crate::compose::build_protected(&draft, 1_757_000_000, "<id@example.test>", entity)
                .expect("a message");

        let read = read(&home.pgp, Opening::Decrypt, &raw, &MessageBody::default());

        assert_eq!(read.mark.tone, Tone::Good, "{:?}", read.mark);
        let inside = read.body.expect("the message that was inside");
        assert!(
            inside
                .text
                .as_deref()
                .is_some_and(|text| text.contains("Meet at six.")),
            "{inside:?}"
        );
    }

    #[test]
    fn an_encrypted_draft_waits_in_gmail_unreadable_and_reopens_as_written() {
        use crate::compose::OutgoingAttachment;
        use crate::protection::{Standard, draft};

        let Some(home) = Home::new() else { return };
        let mut written = draft_to(&home);
        written.cc = vec![mailrs_domain::Address {
            name: Some("Bo Peep".into()),
            email: "bo@example.test".into(),
        }];
        written.bcc = vec![mailrs_domain::Address {
            name: None,
            email: "cy@example.test".into(),
        }];
        written.in_reply_to = Some("<parent@example.test>".into());
        written.references = vec!["<root@example.test>".into(), "<parent@example.test>".into()];
        written.sign = true;
        written.encrypt = true;
        written.attachments = vec![OutgoingAttachment {
            filename: "plan.txt".into(),
            mime_type: "text/plain".into(),
            data: b"Under the mat.".to_vec().into(),
            content_id: None,
        }];
        let part = crate::compose::build_body_part(&written).expect("a body part");
        let entity = draft::for_writer_pgp(&home.pgp, &part, &home.address)
            .expect("gpg answers")
            .expect("gpg holds the writer's own key");
        let raw =
            draft::build(&written, 1_757_000_000, "<id@example.test>", entity).expect("a draft");

        // What Gmail holds: the headers, and none of the words or files.
        let held = String::from_utf8_lossy(&raw);
        assert!(!held.contains("Meet at six"), "{held}");
        assert!(!held.contains("plan.txt"), "{held}");
        assert!(
            held.contains("X-Penguin-Mail-Draft: encrypt; sign\r\n"),
            "{held}"
        );
        assert_eq!(draft::standard_of(&raw), Some(Standard::Pgp));

        let read = read(&home.pgp, Opening::Decrypt, &raw, &MessageBody::default());
        let mut reopened = crate::compose::Draft::new(1, written.from.clone());
        draft::reopen(&raw, Standard::Pgp, read, &mut reopened).expect("it opens");

        assert_eq!(reopened.to, written.to);
        assert_eq!(reopened.cc, written.cc);
        assert_eq!(
            reopened.bcc, written.bcc,
            "the blind copy survives the trip"
        );
        assert_eq!(reopened.subject, "Six");
        assert_eq!(reopened.markdown.trim(), "Meet at six.");
        assert_eq!(reopened.in_reply_to, written.in_reply_to);
        assert_eq!(reopened.references, written.references);
        assert_eq!(reopened.attachments, written.attachments);
        assert!(reopened.encrypt && reopened.sign);
        assert_eq!(reopened.standard, Standard::Pgp);

        // Sending it goes through the same engine as any other message.
        let part = crate::compose::build_body_part(&reopened).expect("a body part");
        let readers = crate::protection::Addressees::of(&reopened).readers(true);
        assert_eq!(readers.hidden, vec!["cy@example.test".to_string()]);
        home.pgp
            .encrypt(
                &part,
                &mailrs_pgp::Readers::named([home.address.clone()]),
                Some(&home.address),
            )
            .expect("the reopened draft encrypts again");
    }

    #[test]
    fn a_writer_with_no_key_of_their_own_gets_no_encrypted_draft() {
        let Some(home) = Home::new() else { return };
        let sealed = crate::protection::draft::for_writer_pgp(
            &home.pgp,
            b"Content-Type: text/plain\r\n\r\nHi\r\n",
            "nobody@example.test",
        )
        .expect("gpg answers");
        assert!(sealed.is_none());
    }

    #[test]
    fn armor_in_the_text_opens_with_its_signature() {
        let Some(home) = Home::new() else { return };
        // What a mail client that writes inline PGP sends: the armor in the
        // body, with its own words around it.
        let armor = String::from_utf8(
            home.pgp
                .encrypt(
                    b"Meet at six.\r\n",
                    &mailrs_pgp::Readers::named([home.address.clone()]),
                    Some(&home.address),
                )
                .expect("an encrypted body"),
        )
        .expect("armor is ascii");
        let block = armor
            .split_once("-----BEGIN PGP MESSAGE-----")
            .map(|(_, rest)| format!("-----BEGIN PGP MESSAGE-----{rest}"))
            .expect("armor in the entity");
        let arrived = body(&format!("Sent from my telephone\n{block}"));
        assert_eq!(opening(&arrived), Some(Opening::Inline));

        // Inline PGP is read out of the text; the raw message lends only
        // its From line.
        let read = read(&home.pgp, Opening::Inline, &home.message(b"\r\n"), &arrived);

        assert_eq!(read.mark.tone, Tone::Good);
        let inside = read.body.expect("the text that was inside");
        assert_eq!(inside.text.as_deref(), Some("Meet at six.\r\n"));
    }

    /// Stops a run that was meant to exercise the real thing from passing on a
    /// computer that cannot. The round trips skip when GnuPG is missing, so a
    /// developer without it can still run the suite; that same skip would let
    /// a build machine report a green S/MIME and OpenPGP suite having tested
    /// nothing. Setting `PENGUIN_MAIL_REQUIRE_CRYPTO` turns the skip into a
    /// failure, which is what a build machine should do.
    fn require_crypto() {
        if std::env::var_os("PENGUIN_MAIL_REQUIRE_CRYPTO").is_some() {
            panic!(
                "PENGUIN_MAIL_REQUIRE_CRYPTO is set and GnuPG is not on PATH, \
                 so these tests would have proved nothing"
            );
        }
    }
}
