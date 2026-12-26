//! DNS through macOS's own resolver, over `DNSServiceQueryRecord` from
//! `dns_sd.h`, which libSystem holds.

use std::ffi::{CString, c_char, c_int, c_void};
use std::ptr;
use std::time::{Duration, Instant};

use crate::net::{RealNetError, SrvRecord};

/// How long one lookup may take. The system reports a name without records
/// at once, so only a server that does not answer uses all of it.
const LIMIT: Duration = Duration::from_secs(8);

/// Record types and the internet class, from RFC 1035 and RFC 2782.
const MX: u16 = 15;
const TXT: u16 = 16;
const SRV: u16 = 33;
const INTERNET: u16 = 1;

/// Flags of `dns_sd.h`. More answers are ready now; this one is new rather
/// than gone; say so when there is no record, instead of waiting for one.
const MORE_COMING: u32 = 0x1;
const ADD: u32 = 0x2;
const RETURN_INTERMEDIATES: u32 = 0x1000;

type ServiceRef = *mut c_void;
type Reply = extern "C" fn(
    ServiceRef,
    flags: u32,
    interface: u32,
    error: i32,
    name: *const c_char,
    kind: u16,
    class: u16,
    length: u16,
    data: *const c_void,
    ttl: u32,
    context: *mut c_void,
);

unsafe extern "C" {
    fn DNSServiceQueryRecord(
        service: *mut ServiceRef,
        flags: u32,
        interface: u32,
        name: *const c_char,
        kind: u16,
        class: u16,
        reply: Reply,
        context: *mut c_void,
    ) -> i32;
    fn DNSServiceRefSockFD(service: ServiceRef) -> c_int;
    fn DNSServiceProcessResult(service: ServiceRef) -> i32;
    fn DNSServiceRefDeallocate(service: ServiceRef);
}

pub(crate) struct Dns;

impl Dns {
    pub(crate) fn new() -> Result<Dns, RealNetError> {
        Ok(Dns)
    }

    /// Each mail exchanger with its preference, as it came.
    pub(crate) async fn mx(&self, name: &str) -> Vec<(u16, String)> {
        let records = ask(name, MX).await;
        records.iter().filter_map(|data| read_mx(data)).collect()
    }

    pub(crate) async fn srv(&self, name: &str) -> Vec<SrvRecord> {
        let records = ask(name, SRV).await;
        records.iter().filter_map(|data| read_srv(data)).collect()
    }

    /// Each record's strings joined.
    pub(crate) async fn txt(&self, name: &str) -> Vec<String> {
        let records = ask(name, TXT).await;
        records.iter().filter_map(|data| read_txt(data)).collect()
    }
}

/// The data of each `kind` record at `name`, off the runtime's threads.
async fn ask(name: &str, kind: u16) -> Vec<Vec<u8>> {
    let Ok(name) = CString::new(name) else {
        return Vec::new();
    };
    tokio::task::spawn_blocking(move || query(&name, kind))
        .await
        .unwrap_or_default()
}

/// What a lookup has found so far.
struct Found {
    kind: u16,
    records: Vec<Vec<u8>>,
    done: bool,
}

/// Ends a lookup however its function returns.
struct Service(ServiceRef);

impl Drop for Service {
    fn drop(&mut self) {
        // SAFETY: the reference came from a call that succeeded, and nothing
        // uses it after this.
        unsafe { DNSServiceRefDeallocate(self.0) };
    }
}

fn query(name: &CString, kind: u16) -> Vec<Vec<u8>> {
    let mut found = Found {
        kind,
        records: Vec::new(),
        done: false,
    };
    let context = ptr::from_mut(&mut found);
    let mut service = ptr::null_mut();
    // SAFETY: the name ends in a zero and outlives the call. The context
    // outlives the service, which ends below, before `found` is read.
    let error = unsafe {
        DNSServiceQueryRecord(
            &mut service,
            RETURN_INTERMEDIATES,
            0,
            name.as_ptr(),
            kind,
            INTERNET,
            answered,
            context.cast(),
        )
    };
    if error != 0 {
        return Vec::new();
    }
    let service = Service(service);
    let until = Instant::now() + LIMIT;
    loop {
        // SAFETY: `answered` runs only inside DNSServiceProcessResult below,
        // on this thread, so nothing else holds the context here.
        if unsafe { (*context).done } {
            break;
        }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        // SAFETY: the service is live.
        let fd = unsafe { DNSServiceRefSockFD(service.0) };
        let mut ready = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let wait = c_int::try_from(left.as_millis()).unwrap_or(c_int::MAX);
        // SAFETY: one pollfd, as the count says.
        match unsafe { libc::poll(&mut ready, 1, wait.max(1)) } {
            0 => break,
            count if count < 0 => {
                if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            _ => {}
        }
        // SAFETY: the service is live, and there is something to read, so
        // this does not wait.
        if unsafe { DNSServiceProcessResult(service.0) } != 0 {
            break;
        }
    }
    drop(service);
    found.records
}

/// Takes one answer. A name that stands for another comes as a CNAME first
/// and is passed over.
extern "C" fn answered(
    _: ServiceRef,
    flags: u32,
    _: u32,
    error: i32,
    _: *const c_char,
    kind: u16,
    _: u16,
    length: u16,
    data: *const c_void,
    _: u32,
    context: *mut c_void,
) {
    // SAFETY: the context is the `Found` that `query` lent for the lookup.
    let found = unsafe { &mut *context.cast::<Found>() };
    if error != 0 {
        found.done = true;
        return;
    }
    if kind != found.kind || flags & ADD == 0 || data.is_null() {
        return;
    }
    // SAFETY: the system hands over `length` bytes, good until this returns.
    let bytes = unsafe { std::slice::from_raw_parts(data.cast::<u8>(), length.into()) };
    found.records.push(bytes.to_vec());
    found.done = flags & MORE_COMING == 0;
}

fn number(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at + 2)?;
    Some(u16::from_be_bytes([bytes[0], bytes[1]]))
}

/// The host name that fills the rest of `data` from `at`, with its root
/// dot. The system has undone the compression a packet uses. A label no
/// host name has makes the record unusable.
fn host(data: &[u8], mut at: usize) -> Option<String> {
    let mut name = String::new();
    loop {
        let length = usize::from(*data.get(at)?);
        at += 1;
        if length == 0 {
            break;
        }
        let label = data.get(at..at + length).filter(|_| length < 64)?;
        let plain = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        if !label.iter().all(plain) {
            return None;
        }
        name.push_str(std::str::from_utf8(label).ok()?);
        name.push('.');
        at += length;
    }
    if name.is_empty() {
        name.push('.');
    }
    (at == data.len()).then_some(name)
}

fn read_mx(data: &[u8]) -> Option<(u16, String)> {
    Some((number(data, 0)?, host(data, 2)?))
}

fn read_srv(data: &[u8]) -> Option<SrvRecord> {
    Some(SrvRecord {
        priority: number(data, 0)?,
        weight: number(data, 2)?,
        port: number(data, 4)?,
        target: host(data, 6)?,
    })
}

fn read_txt(mut data: &[u8]) -> Option<String> {
    let mut joined = String::new();
    while let Some((length, rest)) = data.split_first() {
        let (part, after) = rest.split_at_checked(usize::from(*length))?;
        joined.push_str(&String::from_utf8_lossy(part));
        data = after;
    }
    Some(joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_read_from_the_bytes_the_system_gives() {
        let mx = b"\x00\x0a\x03In1\x07example\x03org\x00";
        assert_eq!(read_mx(mx), Some((10, "In1.example.org.".into())));
        // The null MX and an SRV that offers nothing name the root.
        assert_eq!(read_mx(b"\x00\x00\x00"), Some((0, ".".into())));
        let srv = b"\x00\x01\x00\x02\x03\xe1\x04imap\x07example\x03org\x00";
        let read = read_srv(srv).unwrap();
        assert_eq!((read.priority, read.weight, read.port), (1, 2, 993));
        assert_eq!(read.target, "imap.example.org.");
        assert_eq!(read_txt(b"\x03v=B\x00\x04IMI1").as_deref(), Some("v=BIMI1"));
        assert_eq!(read_txt(b"").as_deref(), Some(""));
    }

    #[test]
    fn a_damaged_record_is_none_and_never_a_panic() {
        let srv = b"\x00\x01\x00\x02\x03\xe1\x04imap\x07example\x03org\x00";
        for cut in 0..srv.len() {
            assert!(read_srv(&srv[..cut]).is_none(), "{cut}");
        }
        assert!(read_srv(&[&srv[..], b"x"].concat()).is_none());
        // A compressed name, and a label with a dot in it.
        assert!(read_mx(b"\x00\x0a\xc0\x0c").is_none());
        assert!(read_mx(b"\x00\x0a\x03a.b\x00").is_none());
        assert!(read_txt(b"\x05abc").is_none());
    }

    #[tokio::test]
    async fn a_name_that_cannot_be_asked_about_answers_nothing() {
        let dns = Dns::new().unwrap();
        assert!(dns.mx("a\0b.").await.is_empty());
        let long = format!("{}.example.", "a".repeat(64));
        assert!(dns.txt(&long).await.is_empty());
    }

    /// Asks the real DNS, so it runs by hand:
    /// `cargo test -p mailrs-discover -- --ignored the_system`.
    #[tokio::test]
    #[ignore = "asks the real DNS"]
    async fn the_system_answers_for_real_names() {
        let dns = Dns::new().unwrap();
        let start = Instant::now();
        let mx = dns.mx("fastmail.com.").await;
        assert!(mx.len() >= 2, "{mx:?}");
        assert!(mx.iter().all(|(_, host)| host.ends_with(".messagingengine.com.")), "{mx:?}");
        let srv = dns.srv("_imaps._tcp.fastmail.com.").await;
        assert!(srv.iter().any(|s| s.port == 993), "{srv:?}");
        let off = dns.srv("_imap._tcp.fastmail.com.").await;
        assert!(off.iter().all(|s| s.target == "."), "{off:?}");
        let txt = dns.txt("fastmail.com.").await;
        assert!(txt.iter().any(|t| t.starts_with("v=spf1")), "{txt:?}");
        assert!(dns.mx("no-such-name.example.com.").await.is_empty());
        assert!(dns.srv("_imaps._tcp.example.com.").await.is_empty());
        // Names without records are known at once.
        assert!(start.elapsed() < LIMIT, "{:?}", start.elapsed());
    }
}
