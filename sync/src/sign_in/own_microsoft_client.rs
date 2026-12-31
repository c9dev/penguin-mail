//! A Microsoft client a person made in their own Entra ID app
//! registration and names to Penguin Mail in one environment variable,
//! for when the built-in client cannot sign in — a tenant that gates
//! third-party clients behind an approval flow, for one. The client is
//! public, with no secret, so one variable names it. An account signed
//! in with one keeps it in the keyring, beside its refresh token, and
//! refreshes through it from then on, whether or not the variable is set
//! at a later start. This mirrors the Google own client beside it, which
//! needs two variables because a Google client carries a secret.

use serde::{Deserialize, Serialize};

/// The variable naming the own Microsoft client's id. Kept apart from
/// `PENGUIN_MAIL_MICROSOFT_CLIENT_ID`, which `built_in_client` reads at
/// build time: the two mean different things, and one name for both
/// would make a build that reads neither ambiguous.
pub const MICROSOFT_ID_VAR: &str = "PENGUIN_MAIL_MICROSOFT_OWN_CLIENT_ID";

/// An own Microsoft client: one id, no secret. No `Debug`, so the id
/// never reaches a log line; it is not a secret, but the Google client
/// hides its id too, and this keeps the two alike.
#[derive(Clone, Serialize, Deserialize)]
pub struct MicrosoftOwnClient {
    client_id: String,
}

impl MicrosoftOwnClient {
    /// The client the id names.
    pub fn new(client_id: impl Into<String>) -> Self {
        MicrosoftOwnClient {
            client_id: client_id.into(),
        }
    }

    /// The client's id, as Entra ID prints it.
    pub fn id(&self) -> &str {
        &self.client_id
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
}

/// The own Microsoft client the environment names now, read at each
/// sign-in. A blank value counts as unset, as for the Google client.
pub fn microsoft_from_env() -> Option<MicrosoftOwnClient> {
    from_id(std::env::var(MICROSOFT_ID_VAR).ok().as_deref())
}

/// The own Microsoft client `value` names, or `None` when it is unset or
/// blank. Split out from [`microsoft_from_env`] so the rule is testable
/// without changing the process environment, as the Google client's
/// `from_values` is.
pub fn from_id(value: Option<&str>) -> Option<MicrosoftOwnClient> {
    value
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(MicrosoftOwnClient::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_names_the_client() {
        let own = from_id(Some("00000000-0000-0000-0000-000000000000")).expect("an id is a client");
        assert_eq!(own.id(), "00000000-0000-0000-0000-000000000000");
    }

    #[test]
    fn no_value_means_no_own_client() {
        assert!(from_id(None).is_none());
    }

    #[test]
    fn a_blank_value_counts_as_unset() {
        assert!(from_id(Some(" ")).is_none());
        assert!(from_id(Some("")).is_none());
    }

    #[test]
    fn a_value_is_trimmed() {
        let own = from_id(Some(" 00000000-0000-0000-0000-000000000000 ")).expect("a padded id");
        assert_eq!(own.id(), "00000000-0000-0000-0000-000000000000");
    }

    #[test]
    fn a_kept_client_reads_back() {
        let own = MicrosoftOwnClient::new("00000000-0000-0000-0000-000000000000");
        let back = MicrosoftOwnClient::decode(&own.encode()).expect("the entry reads back");
        assert_eq!(back.id(), own.id());
    }

    #[test]
    fn an_entry_this_module_did_not_write_is_none() {
        assert!(MicrosoftOwnClient::decode("not json").is_none());
        assert!(MicrosoftOwnClient::decode(r#"{"client_id":""}"#).is_none());
        assert!(MicrosoftOwnClient::decode(r#"{"other":"value"}"#).is_none());
    }

    #[test]
    fn the_variable_is_kept_apart_from_the_build_time_one() {
        assert_eq!(MICROSOFT_ID_VAR, "PENGUIN_MAIL_MICROSOFT_OWN_CLIENT_ID");
        assert_ne!(MICROSOFT_ID_VAR, "PENGUIN_MAIL_MICROSOFT_CLIENT_ID");
    }
}
