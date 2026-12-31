//! A Microsoft client a person made in their own Entra ID app
//! registration and names to Penguin Mail in the environment, for when
//! the built-in client cannot sign in — a tenant that gates third-party
//! clients behind an approval flow, for one. The client is public, with
//! no secret, so one variable names it; an optional second names the
//! tenant its accounts live in. An account signed in with one keeps it
//! in the keyring, beside its refresh token, and refreshes through it
//! from then on, whether or not the variables are set at a later start.
//! This mirrors the Google own client beside it, which needs two
//! variables because a Google client carries a secret.

use mailrs_graph::MicrosoftClient;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// The variable naming the own Microsoft client's id. Kept apart from
/// `PENGUIN_MAIL_MICROSOFT_CLIENT_ID`, which `built_in_client` reads at
/// build time: the two mean different things, and one name for both
/// would make a build that reads neither ambiguous.
pub const MICROSOFT_ID_VAR: &str = "PENGUIN_MAIL_MICROSOFT_OWN_CLIENT_ID";

/// The variable naming the tenant an own Microsoft client signs into, by
/// its directory id (a GUID) or its domain name. Without it, a sign-in
/// goes to Microsoft's `/common/` endpoint, which serves every tenant and
/// personal accounts. Optional, so an own client needs only the id above.
pub const MICROSOFT_TENANT_VAR: &str = "PENGUIN_MAIL_MICROSOFT_OWN_TENANT_ID";

/// An own Microsoft client: an id and, at most, a tenant. Unlike the
/// Google client, it carries no secret, and its id shows on the consent
/// page in the browser anyway, so it may reach a log line.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MicrosoftOwnClient {
    client_id: String,
    /// The tenant to sign into, or `None` for `/common/`. The field is
    /// `#[serde(default)]` so an entry written before a tenant existed
    /// reads back as no tenant rather than as not one this module wrote.
    #[serde(default)]
    tenant: Option<String>,
}

/// Why the environment's values do not make an own Microsoft client.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MicrosoftOwnClientError {
    /// The tenant is named but the client is not. Penguin Mail says so
    /// rather than sign in with the built-in client the person meant to
    /// avoid, as the Google client does with a half pair.
    #[error("{}", tenant_without_client())]
    TenantWithoutClient,
    /// The tenant is neither a directory id nor a domain name.
    #[error("{}", invalid_tenant(.0))]
    InvalidTenant(String),
}

fn tenant_without_client() -> String {
    mailrs_domain::translate::gettext(
        "PENGUIN_MAIL_MICROSOFT_OWN_TENANT_ID is set but PENGUIN_MAIL_MICROSOFT_OWN_CLIENT_ID is not. Set both to sign in with your own Microsoft client, or neither to use Penguin Mail's.",
    )
}

fn invalid_tenant(tenant: &str) -> String {
    mailrs_domain::translate::fill(
        &mailrs_domain::translate::gettext(
            "{tenant} is not a tenant. Use a directory id or a domain name, like contoso.com.",
        ),
        &[("tenant", tenant)],
    )
}

impl MicrosoftOwnClient {
    /// The client the id names, signing into `/common/`.
    pub fn new(client_id: impl Into<String>) -> Self {
        MicrosoftOwnClient {
            client_id: client_id.into(),
            tenant: None,
        }
    }

    /// This client with `tenant` as the tenant to sign into.
    pub fn with_tenant(mut self, tenant: impl Into<String>) -> Self {
        self.tenant = Some(tenant.into());
        self
    }

    /// The client's id, as Entra ID prints it.
    pub fn id(&self) -> &str {
        &self.client_id
    }

    /// The tenant this client signs into, or `None` for `/common/`.
    pub fn tenant(&self) -> Option<&str> {
        self.tenant.as_deref()
    }

    /// The text the keyring keeps for an account.
    pub fn encode(&self) -> String {
        // One string always serializes.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// The client from what the keyring kept, or `None` when the entry
    /// is not one this module wrote.
    pub fn decode(kept: &str) -> Option<Self> {
        let own: MicrosoftOwnClient = serde_json::from_str(kept).ok()?;
        (!own.client_id.trim().is_empty()).then_some(own)
    }

    /// The `MicrosoftClient` this own client signs in through, pointed at
    /// the tenant's endpoints when a tenant is named, and at `/common/`
    /// otherwise.
    pub fn client(&self) -> MicrosoftClient {
        let mut client = MicrosoftClient::new(self.client_id.clone());
        if let Some(tenant) = &self.tenant {
            client = client.with_endpoints(
                format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/authorize"),
                format!("https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token"),
            );
        }
        client
    }
}

/// The own Microsoft client the environment names now, read at each
/// sign-in. A blank client id counts as unset, as for the Google client;
/// a blank tenant counts as unset too, so `/common/` serves the sign-in.
pub fn microsoft_from_env() -> Option<Result<MicrosoftOwnClient, MicrosoftOwnClientError>> {
    from_values(
        std::env::var(MICROSOFT_ID_VAR).ok().as_deref(),
        std::env::var(MICROSOFT_TENANT_VAR).ok().as_deref(),
    )
}

/// The own Microsoft client `client_id` and `tenant` name, or `None` when
/// neither names one. Split out from [`microsoft_from_env`] so the rule
/// is testable without changing the process environment, as the Google
/// client's `from_values` is.
pub fn from_values(
    client_id: Option<&str>,
    tenant: Option<&str>,
) -> Option<Result<MicrosoftOwnClient, MicrosoftOwnClientError>> {
    let client_id = from_id(client_id);
    let tenant = tenant.map(str::trim).filter(|t| !t.is_empty());
    match (client_id, tenant) {
        (Some(own), Some(tenant)) if valid_tenant(tenant) => Some(Ok(own.with_tenant(tenant))),
        (Some(_), Some(_)) => {
            let tenant = tenant.unwrap_or_default().to_string();
            Some(Err(MicrosoftOwnClientError::InvalidTenant(tenant)))
        }
        (Some(own), None) => Some(Ok(own)),
        (None, Some(_)) => Some(Err(MicrosoftOwnClientError::TenantWithoutClient)),
        (None, None) => None,
    }
}

/// The own Microsoft client `value` names, or `None` when it is unset or
/// blank. Split out from [`from_values`] so the id rule is testable on
/// its own.
pub fn from_id(value: Option<&str>) -> Option<MicrosoftOwnClient> {
    value
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(MicrosoftOwnClient::new)
}

/// Whether `tenant` names a tenant Microsoft's sign-in endpoints accept:
/// a directory id (a GUID) or a domain name. The well-known tenants
/// `common`, `organizations`, `consumers` and `clients` are domain-shaped
/// and pass the domain rule too.
pub fn valid_tenant(tenant: &str) -> bool {
    is_guid(tenant) || is_domain(tenant)
}

/// A directory id: five groups of hex digits, eight, four, four, four and
/// twelve long, joined by hyphens, as Entra ID prints one.
fn is_guid(tenant: &str) -> bool {
    let parts: Vec<&str> = tenant.split('-').collect();
    parts.len() == 5
        && parts
            .iter()
            .zip([8, 4, 4, 4, 12])
            .all(|(part, len)| part.len() == len && part.chars().all(|c| c.is_ascii_hexdigit()))
}

/// A domain name: labels of letters, digits and hyphens, joined by dots,
/// with no empty label and no label starting or ending in a hyphen.
fn is_domain(tenant: &str) -> bool {
    !tenant.is_empty()
        && tenant.split('.').all(|label| {
            !label.is_empty()
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_names_the_client() {
        let own = from_id(Some("00000000-0000-0000-0000-000000000000")).expect("an id is a client");
        assert_eq!(own.id(), "00000000-0000-0000-0000-000000000000");
        assert_eq!(own.tenant(), None);
    }

    #[test]
    fn no_value_means_no_own_client() {
        assert!(from_id(None).is_none());
        assert!(from_values(None, None).is_none());
    }

    #[test]
    fn a_blank_value_counts_as_unset() {
        assert!(from_id(Some(" ")).is_none());
        assert!(from_id(Some("")).is_none());
        // A blank tenant counts as unset too, so /common/ serves it.
        let own = from_values(Some("00000000-0000-0000-0000-000000000000"), Some(" "))
            .expect("a client is named")
            .expect("the tenant is unset");
        assert_eq!(own.tenant(), None);
    }

    #[test]
    fn a_value_is_trimmed() {
        let own = from_id(Some(" 00000000-0000-0000-0000-000000000000 ")).expect("a padded id");
        assert_eq!(own.id(), "00000000-0000-0000-0000-000000000000");
    }

    #[test]
    fn a_tenant_accompanies_the_client() {
        let own = from_values(
            Some("00000000-0000-0000-0000-000000000000"),
            Some("contoso.com"),
        )
        .expect("both values name a client")
        .expect("the tenant is valid");
        assert_eq!(own.tenant(), Some("contoso.com"));
    }

    #[test]
    fn a_tenant_without_a_client_is_an_error() {
        match from_values(None, Some("contoso.com")) {
            Some(Err(MicrosoftOwnClientError::TenantWithoutClient)) => {}
            other => panic!("a tenant without a client should be an error, got {other:?}"),
        }
    }

    #[test]
    fn an_invalid_tenant_is_an_error() {
        for tenant in ["contoso com", "contoso.com.", "-contoso.com", "con_toso"] {
            match from_values(Some("00000000-0000-0000-0000-000000000000"), Some(tenant)) {
                Some(Err(MicrosoftOwnClientError::InvalidTenant(given))) => {
                    assert_eq!(given, tenant, "{tenant} is not a tenant");
                }
                other => panic!("{tenant} should be an invalid tenant, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_directory_id_or_a_domain_is_a_tenant() {
        assert!(valid_tenant("00000000-0000-0000-0000-000000000000"));
        assert!(valid_tenant("contoso.com"));
        assert!(valid_tenant("contoso.onmicrosoft.com"));
        // The well-known tenants pass the domain rule too.
        for well_known in ["common", "organizations", "consumers", "clients"] {
            assert!(valid_tenant(well_known), "{well_known} is a tenant");
        }
        assert!(!valid_tenant(""));
        assert!(!valid_tenant("contoso com"));
        assert!(!valid_tenant("con_toso"));
        // A near-miss GUID is still a domain, hyphens and all, so it is
        // a valid tenant; only the shape rules above decide.
        assert!(valid_tenant("0000000-0000-0000-0000-000000000000"));
    }

    #[test]
    fn a_kept_client_reads_back() {
        let own = MicrosoftOwnClient::new("00000000-0000-0000-0000-000000000000");
        let back = MicrosoftOwnClient::decode(&own.encode()).expect("the entry reads back");
        assert_eq!(back.id(), own.id());
        assert_eq!(back.tenant(), None);
    }

    #[test]
    fn a_kept_tenant_reads_back() {
        let own = MicrosoftOwnClient::new("00000000-0000-0000-0000-000000000000")
            .with_tenant("contoso.com");
        let back = MicrosoftOwnClient::decode(&own.encode()).expect("the entry reads back");
        assert_eq!(back.id(), own.id());
        assert_eq!(back.tenant(), Some("contoso.com"));
    }

    #[test]
    fn an_entry_without_a_tenant_reads_as_common() {
        // An entry written before a tenant existed has no tenant field;
        // it must still read back as a client, signing into /common/.
        let back =
            MicrosoftOwnClient::decode(r#"{"client_id":"00000000-0000-0000-0000-000000000000"}"#)
                .expect("an older entry reads back");
        assert_eq!(back.tenant(), None);
    }

    #[test]
    fn an_entry_this_module_did_not_write_is_none() {
        assert!(MicrosoftOwnClient::decode("not json").is_none());
        assert!(MicrosoftOwnClient::decode(r#"{"client_id":""}"#).is_none());
        assert!(MicrosoftOwnClient::decode(r#"{"other":"value"}"#).is_none());
    }

    #[test]
    fn a_tenant_changes_the_endpoints_and_a_plain_client_does_not() {
        let plain = MicrosoftOwnClient::new("00000000-0000-0000-0000-000000000000").client();
        let with_tenant = MicrosoftOwnClient::new("00000000-0000-0000-0000-000000000000")
            .with_tenant("contoso.com")
            .client();
        let pkce = mailrs_graph::Pkce::generate();
        let plain_url = plain
            .authorize_url("http://localhost:8080", &pkce, "state", None)
            .expect("the plain client builds a URL");
        let tenant_url = with_tenant
            .authorize_url("http://localhost:8080", &pkce, "state", None)
            .expect("the tenant client builds a URL");
        assert!(
            plain_url.starts_with("https://login.microsoftonline.com/common/oauth2/v2.0/"),
            "{plain_url}"
        );
        assert!(
            tenant_url.starts_with("https://login.microsoftonline.com/contoso.com/oauth2/v2.0/"),
            "{tenant_url}"
        );
    }
}
