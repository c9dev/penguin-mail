//! From an email address to the servers that hold its mail. Discovery
//! asks the built-in provider table, the domain's MX records, autoconfig
//! files, SRV records and a probe, and sends nothing but the address's
//! domain to anyone. It knows nothing of the store or the window.

mod autoconfig;
mod dav;
mod dns;
mod find;
mod jmap;
mod name;
pub use name::ascii_domain;
mod net;
mod probe;
mod srv;
mod table;

/// Answers DNS, HTTPS and TCP from memory. Discovery's own tests always
/// have it; anyone else asks for the `fake` feature.
#[cfg(any(test, feature = "fake"))]
pub mod fake;

pub use dav::{DavHints, Hint, SieveHint, dav_hints};
pub use find::{STEP_LIMIT, find, table_only};
pub use jmap::{JmapFound, JmapProvider, find_jmap};
pub use net::{Net, RealNet, RealNetError, SrvRecord};
pub use table::{GoogleServers, google_servers};
pub use table::{ProviderServices, jmap_named, jmap_session_named, services_of};
pub use table::{listed_domains, provider_named, resolved_provider_name};

use serde::Deserialize;

/// What discovery found for one address.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub verdict: Verdict,
    /// Best first. Empty unless the verdict is `Servers`.
    pub candidates: Vec<Candidate>,
}

impl Found {
    pub(crate) fn nothing() -> Found {
        Found {
            verdict: Verdict::NothingFound,
            candidates: Vec::new(),
        }
    }

    /// `Servers` with `candidates`, or `None` when there are none, so a
    /// step that found no usable server counts as a step that found
    /// nothing.
    pub(crate) fn servers(candidates: Vec<Candidate>) -> Option<Found> {
        (!candidates.is_empty()).then_some(Found {
            verdict: Verdict::Servers,
            candidates,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Servers,
    /// The provider has no IMAP (Tuta, HEY) or the app cannot reach it yet (Proton Mail).
    Unreachable {
        provider: String,
        reason: Unreachable,
    },
    /// A Google Workspace domain, found by MX: the Google sign-in serves it.
    Google,
    /// A Microsoft 365 or Outlook domain: the Microsoft sign-in serves it.
    Microsoft,
    NothingFound,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreachable {
    NoImap,
    NotYet,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub source: Source,
    pub provider: Option<ProviderInfo>,
    /// `None` for a provider that offers POP3 and no IMAP; `pop3` then
    /// holds its incoming server.
    pub imap: Option<Server>,
    pub smtp: Server,
    /// The POP3 server the same source names. Add Account offers it beside
    /// an IMAP server, and signs in to it when there is no IMAP server.
    pub pop3: Option<Server>,
    /// The person must confirm these host names before the password goes out.
    pub confirm: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Table,
    Mx,
    Autoconfig,
    Ispdb,
    MxAutoconfig,
    Srv,
    WellKnown,
    Probe,
    Manual,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Server {
    pub host: String,
    pub port: u16,
    pub security: Security,
    pub user_name: UserName,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Security {
    Tls,
    StartTls,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserName {
    Address,
    /// The part before the @ first, then the full address if the server
    /// refuses that: for a provider whose page or autoconfig file names
    /// the local part as the user name.
    LocalPartFirst,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    pub name: String,
    pub password: PasswordKind,
    pub app_password_url: Option<String>,
    pub enable_imap_url: Option<String>,
    pub documentation_url: Option<String>,
    pub files_sent_mail: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasswordKind {
    AppPassword,
    AccountPassword,
    AppPasswordWithTwoStep,
}

/// One candidate for each IMAP server with each SMTP server, in the order
/// given: the first IMAP server with every SMTP server, then the next.
/// Each carries `pop3`, the POP3 server the same source names. With no
/// IMAP server, `pop3` takes its place, so a provider that offers POP3
/// alone still gets a candidate for each SMTP server.
pub(crate) fn pairs(
    source: Source,
    provider: Option<&ProviderInfo>,
    imap: &[Server],
    smtp: &[Server],
    pop3: Option<&Server>,
    confirm: bool,
) -> Vec<Candidate> {
    if imap.is_empty() {
        let Some(pop3) = pop3 else {
            return Vec::new();
        };
        return smtp
            .iter()
            .map(|smtp| Candidate {
                source,
                provider: provider.cloned(),
                imap: None,
                smtp: smtp.clone(),
                pop3: Some(pop3.clone()),
                confirm,
            })
            .collect();
    }
    imap.iter()
        .flat_map(|imap| {
            smtp.iter().map(move |smtp| Candidate {
                source,
                provider: provider.cloned(),
                imap: Some(imap.clone()),
                smtp: smtp.clone(),
                pop3: pop3.cloned(),
                confirm,
            })
        })
        .collect()
}
