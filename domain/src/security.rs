//! What a message's own headers say about how it travelled and who sent
//! it: TLS on the last hop, DKIM, SPF and DMARC. Only what the account's
//! own receiving server wrote counts (see `booking::verified`); anything
//! else, and anything missing, is unknown and never a pass.

use serde::{Deserialize, Serialize};

use crate::booking::{Receiver, front_door, registrable, trusts};
use crate::{Authentication, Provenance};

/// How DKIM went. A pass counts only when the signer's domain is the
/// sender's, since anyone can sign mail with their own key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dkim {
    /// Passed, signed by the From domain or a subdomain of it.
    Aligned,
    /// Passed, signed by some other domain.
    Other,
    Failed,
}

/// The four checks, each `None` while unknown. A bool is a pass or a fail.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Security {
    /// The last hop into the account's server used TLS.
    pub tls: Option<bool>,
    pub dkim: Option<Dkim>,
    pub spf: Option<bool>,
    pub dmarc: Option<bool>,
}

/// What the sender checks add up to, for the one mark a row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// The signature is the sender's own and DMARC passed.
    Full,
    /// Something passed, but not all of that.
    Partial,
    /// A check failed.
    Warning,
}

/// The checks the receiving server's headers give for a message from
/// `from` (an address), judged against the account's own `receiver`.
pub fn assess(receiver: &Receiver<'_>, from: &str, provenance: &Provenance) -> Security {
    let auth = provenance
        .authentication
        .as_ref()
        .filter(|a| trusts(receiver, a.server.as_deref()));
    Security {
        // The topmost line the sender's server connected through that says something: the
        // sender can only add lines below the ones the server wrote.
        tls: provenance
            .hops
            .iter()
            .filter(|hop| front_door(receiver, &hop.by))
            .find_map(|hop| hop.tls),
        dkim: auth.and_then(|a| dkim(a, from)),
        spf: auth.and_then(|a| a.spf),
        dmarc: auth.and_then(|a| a.dmarc),
    }
}

fn dkim(auth: &Authentication, from: &str) -> Option<Dkim> {
    let from = registrable(from);
    if auth
        .dkim
        .iter()
        .any(|signer| from.is_some() && registrable(signer) == from)
    {
        Some(Dkim::Aligned)
    } else if !auth.dkim.is_empty() {
        Some(Dkim::Other)
    } else {
        auth.dkim_failed.then_some(Dkim::Failed)
    }
}

impl Security {
    /// `None` while no sender check passed or failed, so a row shows no mark
    /// at all. A clear-text hop is listed with the checks but is not one
    /// of the sender's, so it never turns the shield into a warning.
    pub fn level(self) -> Option<Level> {
        let failed =
            self.dkim == Some(Dkim::Failed) || self.spf == Some(false) || self.dmarc == Some(false);
        let passed = self.tls == Some(true)
            || matches!(self.dkim, Some(Dkim::Aligned | Dkim::Other))
            || self.spf == Some(true)
            || self.dmarc == Some(true);
        if failed {
            Some(Level::Warning)
        } else if self.dkim == Some(Dkim::Aligned) && self.dmarc == Some(true) {
            Some(Level::Full)
        } else {
            passed.then_some(Level::Partial)
        }
    }

    /// This reading, with `earlier` answering what it leaves unknown. A body
    /// read again from the cache has no `Received` lines to judge.
    pub fn or(self, earlier: Security) -> Security {
        Security {
            tls: self.tls.or(earlier.tls),
            dkim: self.dkim.or(earlier.dkim),
            spf: self.spf.or(earlier.spf),
            dmarc: self.dmarc.or(earlier.dmarc),
        }
    }

    /// The stored form: two bits a check, 0 unknown, 1 pass, 2 fail, and
    /// for DKIM 3 for a pass by another domain.
    pub fn to_bits(self) -> u8 {
        let flag = |v: Option<bool>| v.map_or(0, |pass| if pass { 1 } else { 2 });
        let dkim = match self.dkim {
            None => 0,
            Some(Dkim::Aligned) => 1,
            Some(Dkim::Failed) => 2,
            Some(Dkim::Other) => 3,
        };
        flag(self.tls) | dkim << 2 | flag(self.spf) << 4 | flag(self.dmarc) << 6
    }

    pub fn from_bits(bits: u8) -> Security {
        let flag = |two: u8| match two & 3 {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
        Security {
            tls: flag(bits),
            dkim: match bits >> 2 & 3 {
                1 => Some(Dkim::Aligned),
                2 => Some(Dkim::Failed),
                3 => Some(Dkim::Other),
                _ => None,
            },
            spf: flag(bits >> 4),
            dmarc: flag(bits >> 6),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bits_round_trip_every_combination() {
        let flags = [None, Some(true), Some(false)];
        let dkims = [
            None,
            Some(Dkim::Aligned),
            Some(Dkim::Other),
            Some(Dkim::Failed),
        ];
        for tls in flags {
            for dkim in dkims {
                for spf in flags {
                    for dmarc in flags {
                        let security = Security {
                            tls,
                            dkim,
                            spf,
                            dmarc,
                        };
                        assert_eq!(Security::from_bits(security.to_bits()), security);
                    }
                }
            }
        }
    }

    #[test]
    fn a_later_reading_keeps_what_an_earlier_one_knew() {
        let earlier = Security {
            tls: Some(true),
            spf: Some(true),
            ..Security::default()
        };
        let later = Security {
            spf: Some(false),
            dmarc: Some(true),
            ..Security::default()
        };
        let merged = later.or(earlier);
        assert_eq!(
            (merged.tls, merged.spf, merged.dmarc),
            (Some(true), Some(false), Some(true))
        );
    }

    #[test]
    fn the_level_follows_the_checks() {
        let pass = Security {
            tls: None,
            dkim: Some(Dkim::Aligned),
            spf: None,
            dmarc: Some(true),
        };
        assert_eq!(pass.level(), Some(Level::Full));
        let other = Security {
            dkim: Some(Dkim::Other),
            ..pass
        };
        assert_eq!(other.level(), Some(Level::Partial));
        let tls_only = Security {
            tls: Some(true),
            ..Security::default()
        };
        assert_eq!(tls_only.level(), Some(Level::Partial));
        let failed = Security {
            spf: Some(false),
            ..pass
        };
        assert_eq!(failed.level(), Some(Level::Warning));
        assert_eq!(Security::default().level(), None);
        let clear = Security {
            tls: Some(false),
            ..Security::default()
        };
        assert_eq!(
            clear.level(),
            None,
            "a clear-text hop alone says nothing of the sender"
        );
        assert_eq!(
            Security {
                tls: Some(false),
                ..pass
            }
            .level(),
            Some(Level::Full)
        );
    }
}
