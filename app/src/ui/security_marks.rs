//! The words and icons of the security marks in the message list: the lock
//! or seal for a wrapper, and one shield that sums the sender checks.

use mailrs_domain::security::{Dkim, Level, Security};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Protection, ThreadSummary};

/// What the row says for a thread's wrapper, or nothing for none.
pub fn protection_word(protection: Option<Protection>) -> Option<String> {
    match protection? {
        Protection::Encrypted | Protection::SmimeEnveloped => Some(gettext("Encrypted")),
        Protection::Signed | Protection::SmimeSigned | Protection::SmimeOpaque => {
            Some(gettext("Signed"))
        }
    }
}

/// The shield's icon and style class for what the checks add up to.
pub fn shield(level: Level) -> (&'static str, &'static str) {
    match level {
        Level::Full => ("penguin-mail-shield-symbolic", "auth-full"),
        Level::Partial => ("penguin-mail-shield-half-symbolic", "auth-partial"),
        Level::Warning => ("penguin-mail-shield-alert-symbolic", "auth-warning"),
    }
}

/// The shield's level, or none while the marks are off or nothing is known.
pub fn level(thread: &ThreadSummary) -> Option<Level> {
    thread.security?.level()
}

pub fn summary(level: Level) -> String {
    match level {
        Level::Full => gettext("Sender checks passed"),
        Level::Partial => gettext("Some security checks passed"),
        Level::Warning => gettext("A security check failed"),
    }
}

/// One line a check, for the tooltip and the screen reader: the four
/// checks the server's headers give, then the wrapper when there is one.
pub fn lines(security: Security, protection: Option<Protection>) -> Vec<String> {
    let flag = |pass: Option<bool>, yes: &str, no: &str| match pass {
        Some(true) => yes.to_string(),
        Some(false) => no.to_string(),
        None => gettext("Unknown"),
    };
    let passed = gettext("Passed");
    let failed = gettext("Failed");
    let dkim = match security.dkim {
        Some(Dkim::Aligned) => passed.clone(),
        Some(Dkim::Other) => gettext("Passed, signed by another domain"),
        Some(Dkim::Failed) => failed.clone(),
        None => gettext("Unknown"),
    };
    let line = |check: &str, result: &str| {
        fill(
            &gettext("{check}: {result}"),
            &[("check", check), ("result", result)],
        )
    };
    let mut lines = vec![
        line(
            "TLS",
            &flag(
                security.tls,
                &gettext("Encrypted"),
                &gettext("Not encrypted"),
            ),
        ),
        line("DKIM", &dkim),
        line("SPF", &flag(security.spf, &passed, &failed)),
        line("DMARC", &flag(security.dmarc, &passed, &failed)),
    ];
    if let (Some(protection), Some(word)) = (protection, protection_word(protection)) {
        let name = if protection.is_smime() {
            "S/MIME"
        } else {
            "OpenPGP"
        };
        lines.push(line(name, &word));
    }
    lines
}

/// The shield's tooltip and its spoken label: the summary, then each check.
pub fn details(thread: &ThreadSummary) -> Option<String> {
    let security = thread.security?;
    let summary = summary(security.level()?);
    let mut text = vec![summary];
    text.extend(lines(security, thread.protection));
    Some(text.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_check_has_a_line_and_unknown_is_said_plainly() {
        let security = Security {
            tls: Some(true),
            dkim: Some(Dkim::Other),
            spf: Some(false),
            dmarc: None,
        };
        assert_eq!(
            lines(security, Some(Protection::SmimeSigned)),
            [
                "TLS: Encrypted",
                "DKIM: Passed, signed by another domain",
                "SPF: Failed",
                "DMARC: Unknown",
                "S/MIME: Signed",
            ]
        );
        assert_eq!(
            lines(Security::default(), Some(Protection::Encrypted))[4],
            "OpenPGP: Encrypted"
        );
    }

    #[test]
    fn a_row_with_nothing_known_has_no_shield() {
        let mut thread = ThreadSummary::default();
        assert_eq!(details(&thread), None);
        thread.security = Some(Security::default());
        assert_eq!(details(&thread), None);
        thread.security = Some(Security {
            spf: Some(false),
            ..Security::default()
        });
        assert!(details(&thread).is_some_and(|t| t.starts_with("A security check failed\n")));
    }
}
