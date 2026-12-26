//! The MX, SRV and TXT records of a name, which the system's own lookup
//! calls do not give. On a Mac the system does have a call for them, and it
//! is the one to use: encrypted DNS and the servers a VPN adds for some
//! domains are settings only the system's resolver follows. Elsewhere
//! hickory asks the DNS servers the system names.

#[cfg(not(target_os = "macos"))]
mod hickory;
#[cfg(target_os = "macos")]
mod mac;

#[cfg(not(target_os = "macos"))]
pub(crate) use hickory::Dns;
#[cfg(target_os = "macos")]
pub(crate) use mac::Dns;
