//! Lines the main window says on its own, not in answer to a press: the
//! Archive folder an archive made, a rule change a server refused after it
//! waited, and preferences that could not be read. Both front ends word
//! them here and show them as a toast.

use std::path::Path;

use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};

/// The line when archiving made `account`'s Archive folder, called
/// `name`, because its server had none.
pub fn archive_made(account: &Account, name: &str) -> String {
    let provider = mailrs_discover::resolved_provider_name(account.provider_name());
    fill(
        &gettext("Made a folder called “{name}” on {provider} for archived mail"),
        &[("name", name), ("provider", &provider)],
    )
}

/// The line when a server refused a rule change that waited for it, in
/// the server's own words.
pub fn rule_refused(reason: &str) -> String {
    fill(
        &gettext("A rule that waited was refused: {reason}"),
        &[("reason", reason)],
    )
}

/// The line when the preferences file did not parse and moved to `aside`,
/// so the app started from the defaults.
pub fn settings_broken(aside: &Path) -> String {
    let name = aside
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    fill(
        &gettext(
            "Your preferences could not be read, so Penguin Mail started from the defaults. The old file is kept as {file}.",
        ),
        &[("file", &name)],
    )
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(provider: Provider, provider_name: Option<&str>) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "ann@example.com".into(),
            state: AccountState::Ok,
            provider,
            provider_name: provider_name.map(str::to_owned),
        }
    }

    #[test]
    fn the_archive_line_names_the_folder_and_the_provider() {
        let line = archive_made(&account(Provider::Jmap, Some("Fastmail")), "Archive");
        assert_eq!(
            line,
            "Made a folder called “Archive” on Fastmail for archived mail"
        );
    }

    #[test]
    fn a_refused_rule_carries_the_servers_words() {
        assert_eq!(
            rule_refused("no such folder"),
            "A rule that waited was refused: no such folder"
        );
    }

    #[test]
    fn broken_preferences_name_only_the_file_kept_aside() {
        let line = settings_broken(Path::new("/home/ann/.config/x/settings.toml.broken-12"));
        assert!(line.ends_with("kept as settings.toml.broken-12."), "{line}");
        assert!(!line.contains("/home/ann"), "{line}");
    }
}
