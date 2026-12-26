//! DNS through hickory, which asks the servers the system names.

use hickory_resolver::TokioResolver;
use hickory_resolver::proto::rr::RData;

use crate::net::{RealNetError, SrvRecord};

pub(crate) struct Dns {
    resolver: TokioResolver,
}

impl Dns {
    pub(crate) fn new() -> Result<Dns, RealNetError> {
        let mut builder = TokioResolver::builder_tokio()?;
        // Windows Firewall asks the person to allow the app on public
        // networks when a query socket binds a port hickory picked itself;
        // a port the system picks raises no prompt.
        builder.options_mut().os_port_selection = cfg!(windows);
        Ok(Dns {
            resolver: builder.build()?,
        })
    }

    /// Each mail exchanger with its preference, as it came.
    pub(crate) async fn mx(&self, name: &str) -> Vec<(u16, String)> {
        let Ok(lookup) = self.resolver.mx_lookup(name).await else {
            return Vec::new();
        };
        lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::MX(mx) => Some((mx.preference, mx.exchange.to_ascii())),
                _ => None,
            })
            .collect()
    }

    pub(crate) async fn srv(&self, name: &str) -> Vec<SrvRecord> {
        let Ok(lookup) = self.resolver.srv_lookup(name).await else {
            return Vec::new();
        };
        // A domain with wildcard DNS answers a name it has no SRV for with
        // a CNAME. Only SRV records count.
        lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::SRV(srv) => Some(SrvRecord {
                    priority: srv.priority,
                    weight: srv.weight,
                    port: srv.port,
                    target: srv.target.to_ascii(),
                }),
                _ => None,
            })
            .collect()
    }

    /// Each record's strings joined.
    pub(crate) async fn txt(&self, name: &str) -> Vec<String> {
        let Ok(lookup) = self.resolver.txt_lookup(name).await else {
            return Vec::new();
        };
        lookup
            .answers()
            .iter()
            .filter_map(|record| match &record.data {
                RData::TXT(txt) => Some(
                    txt.txt_data
                        .iter()
                        .map(|part| String::from_utf8_lossy(part))
                        .collect::<String>(),
                ),
                _ => None,
            })
            .collect()
    }
}
