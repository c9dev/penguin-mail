//! What Settings says about signing and encryption: which program holds
//! the person's keys, which of their addresses it holds one for, and the
//! two switches that decide the defaults.
//!
//! One group covers both standards, because the writer chooses to sign or
//! to encrypt rather than choosing between OpenPGP and S/MIME. Every answer
//! here means running a program, so the lines come from [`lines`], which
//! asks through `Core::gpg` and `Core::gpgsm` and so through
//! `mailrs_pgp::gnupg::Program::run` with the rules the engines set: a key
//! listing never asks for a passphrase.

use mailrs_domain::translate::{fill, fill_plural, gettext};

use crate::core::Core;
use crate::protection;
use crate::settings::Settings;
use crate::{pgp, smime};

/// What the group says that only a program can answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines {
    /// The group's footer: which programs sign and encrypt.
    pub description: String,
    /// What gpg holds for the person's addresses; none without gpg.
    pub keys: Option<String>,
    /// What gpgsm holds; none without gpgsm.
    pub certificates: Option<String>,
}

/// One program with the version it reported, for the line naming what the
/// signing runs through. A program that would not say leaves the number
/// out rather than guessing at one.
pub fn named(program: &str, version: Option<String>) -> String {
    match version {
        Some(version) => format!("{program} {version}"),
        None => program.to_string(),
    }
}

/// The footer, its verb agreeing with the programs: "gpg, which holds" but
/// "gpg and gpgsm, which hold".
pub fn programs_line(programs: &[String]) -> String {
    let named = protection::joined(&programs.iter().map(String::as_str).collect::<Vec<_>>());
    fill_plural(
        "Penguin Mail signs and encrypts through {programs}, which holds your \
         keys and asks for your passphrase itself.",
        "Penguin Mail signs and encrypts through {programs}, which hold your \
         keys and ask for your passphrase themselves.",
        programs.len(),
        &[("programs", &named)],
    )
}

/// Every address the person sends from: each account's own and every
/// send-as alias, each once, in order.
pub fn addresses_of(accounts: &[String], settings: &Settings) -> Vec<String> {
    let mut addresses: Vec<String> = accounts.to_vec();
    for alias in settings.send_as.values().flatten() {
        addresses.push(alias.email.clone());
    }
    addresses.sort();
    addresses.dedup();
    addresses
}

/// Asks gpg and gpgsm which versions they are and what they hold for
/// `addresses`.
pub async fn lines(core: &Core, addresses: &[String]) -> Lines {
    let mut programs = Vec::new();
    let mut keys = None;
    let mut certificates = None;
    if core.has_gpg() {
        let version = core.gpg(|pgp| Ok(pgp::version(pgp))).await;
        programs.push(named("gpg", version.ok().flatten()));
        let wanted = addresses.to_vec();
        keys = Some(match core.gpg(move |pgp| pgp.keys_for(&wanted)).await {
            Ok(held) => pgp::own_keys(&held),
            Err(err) => fill(
                &gettext("gpg could not be asked: {reason}"),
                &[("reason", &err.to_string())],
            ),
        });
    }
    if core.has_gpgsm() {
        let version = core.gpgsm(|smime| Ok(smime::version(smime))).await;
        programs.push(named("gpgsm", version.ok().flatten()));
        let wanted = addresses.to_vec();
        certificates = Some(
            match core
                .gpgsm(move |smime| smime.signing_certificates(&wanted))
                .await
            {
                Ok(held) => smime::own_certificates(&held),
                Err(err) => fill(
                    &gettext("gpgsm could not be asked: {reason}"),
                    &[("reason", &err.to_string())],
                ),
            },
        );
    }
    Lines {
        description: programs_line(&programs),
        keys,
        certificates,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compose::SendAsAddress;

    #[test]
    fn one_program_agrees_its_verb() {
        assert_eq!(
            programs_line(&["gpg 2.4.8".to_string()]),
            "Penguin Mail signs and encrypts through gpg 2.4.8, which holds your keys and \
             asks for your passphrase itself."
        );
    }

    #[test]
    fn two_programs_agree_theirs() {
        assert_eq!(
            programs_line(&["gpg 2.4.8".to_string(), "gpgsm 2.4.8".to_string()]),
            "Penguin Mail signs and encrypts through gpg 2.4.8 and gpgsm 2.4.8, which hold \
             your keys and ask for your passphrase themselves."
        );
    }

    #[test]
    fn a_program_that_will_not_say_its_version_goes_by_its_name() {
        assert_eq!(named("gpg", None), "gpg");
        assert_eq!(named("gpgsm", Some("2.4.8".into())), "gpgsm 2.4.8");
    }

    #[test]
    fn the_addresses_are_the_accounts_and_their_aliases_once_each() {
        let mut settings = Settings::default();
        settings.send_as.insert(
            "b@example.test".into(),
            vec![
                SendAsAddress {
                    email: "a@example.test".into(),
                    ..SendAsAddress::default()
                },
                SendAsAddress {
                    email: "c@example.test".into(),
                    ..SendAsAddress::default()
                },
            ],
        );
        let accounts = vec!["b@example.test".to_string(), "a@example.test".to_string()];
        assert_eq!(
            addresses_of(&accounts, &settings),
            ["a@example.test", "b@example.test", "c@example.test"]
        );
    }
}
