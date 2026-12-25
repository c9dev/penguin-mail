//! The demo's stand-in for a CalDAV or CardDAV server a person types, so
//! the Servers sheet can be driven with no network: any address on a
//! `.example` host answers, and nothing else does.

use crate::BackendError;
use crate::services::finding::ServiceProbe;
use mailrs_dav::Kind;
use mailrs_sieve::script::Extensions;

pub struct DemoProbe;

impl ServiceProbe for DemoProbe {
    async fn dav(
        &self,
        url: &str,
        _user: &str,
        _password: &str,
        _kind: Kind,
    ) -> Result<(), BackendError> {
        // The host sits between the scheme and the first slash or port.
        let host = url
            .split_once("://")
            .map(|(_, rest)| rest)
            .and_then(|rest| rest.split(['/', ':', '?']).next())
            .unwrap_or_default();
        match host.ends_with(".example") {
            true => Ok(()),
            false => Err(BackendError::Refused(
                "The demo's servers all live on .example addresses.".into(),
            )),
        }
    }

    async fn sieve(
        &self,
        _host: &str,
        _port: u16,
        _user: &str,
        _password: &str,
    ) -> Result<Extensions, BackendError> {
        Err(BackendError::Refused(
            "The demo has no ManageSieve server.".into(),
        ))
    }
}
