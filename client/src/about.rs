//! What the About window says: the version, who made the app, what it is
//! for, where a POP3 account's mail is kept, and the links. Each front end
//! draws these its own way and adds what only it can do, such as the
//! update button on Linux.

use std::path::Path;

use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};

pub const REPOSITORY: &str = "https://github.com/c9dev/penguin-mail";
pub const DONATE_URL: &str = "https://github.com/sponsors/g0shed";
pub const DEVELOPER: &str = "Pivotd";
pub const DEVELOPER_URL: &str = "https://pivotd.com";

/// A row that opens a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub title: String,
    /// A word under the title, such as the license's name.
    pub subtitle: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub version: String,
    pub developer: &'static str,
    pub developer_url: &'static str,
    /// One line on what the app is, naming the system it runs on.
    pub summary: String,
    /// The file to back up, named only when some account's mail lives
    /// there alone.
    pub store: Option<String>,
    /// One line for each such account.
    pub kept_here: Vec<String>,
    pub links: Vec<Link>,
}

/// The page for a build that runs on `os`, a proper noun the translators
/// keep as it is ("Linux", "macOS"). `store` is the mail store's file.
pub fn page(os: &str, store: &Path, accounts: &[Account]) -> Page {
    let kept_here = crate::offered::kept_here_lines(accounts);
    let link = |title: String, subtitle: Option<&str>, url: String| Link {
        title,
        subtitle: subtitle.map(str::to_string),
        url,
    };
    Page {
        version: fill(
            &gettext("Version {version}"),
            &[("version", env!("CARGO_PKG_VERSION"))],
        ),
        developer: DEVELOPER,
        developer_url: DEVELOPER_URL,
        summary: fill(
            &gettext("Mail and calendar for {os}. Your mail stays on your computer."),
            &[("os", os)],
        ),
        store: (!kept_here.is_empty()).then(|| store.display().to_string()),
        kept_here,
        links: vec![
            link(
                gettext("What's New"),
                None,
                format!("{REPOSITORY}/blob/main/CHANGELOG.md"),
            ),
            link(gettext("Website"), None, REPOSITORY.into()),
            link(gettext("Donate"), None, DONATE_URL.into()),
            link(
                gettext("Report a Problem"),
                None,
                format!("{REPOSITORY}/issues/new/choose"),
            ),
            link(
                gettext("License"),
                Some("GPL-3.0-or-later"),
                format!("{REPOSITORY}/blob/main/LICENSE"),
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(provider: Provider, email: &str) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: email.into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    #[test]
    fn the_summary_names_the_system_it_runs_on() {
        let page = page("macOS", Path::new("/x/mailrs.db"), &[]);
        assert_eq!(
            page.summary,
            "Mail and calendar for macOS. Your mail stays on your computer."
        );
        assert_eq!(
            page.version,
            format!("Version {}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn the_file_to_back_up_shows_only_with_a_pop3_account() {
        let none = page(
            "Linux",
            Path::new("/x/mailrs.db"),
            &[account(Provider::Imap, "a@x.example")],
        );
        assert_eq!(none.store, None);
        assert!(none.kept_here.is_empty());
        let some = page(
            "Linux",
            Path::new("/x/mailrs.db"),
            &[
                account(Provider::Imap, "a@x.example"),
                account(Provider::Pop3, "b@x.example"),
            ],
        );
        assert_eq!(some.store.as_deref(), Some("/x/mailrs.db"));
        assert_eq!(some.kept_here.len(), 1);
        assert!(some.kept_here[0].starts_with("Mail from b@x.example is kept only"));
    }

    #[test]
    fn the_links_are_the_five_the_window_has_in_order() {
        let page = page("Linux", Path::new("/x"), &[]);
        let titles: Vec<&str> = page.links.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "What's New",
                "Website",
                "Donate",
                "Report a Problem",
                "License"
            ]
        );
        assert_eq!(
            page.links[3].url,
            "https://github.com/c9dev/penguin-mail/issues/new/choose"
        );
        assert_eq!(page.links[4].subtitle.as_deref(), Some("GPL-3.0-or-later"));
        assert!(page.links.iter().all(|l| l.url.starts_with("https://")));
    }
}
