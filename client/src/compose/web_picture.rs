//! A copy of a picture that the body being written names only by its
//! address.
//!
//! The message goes out naming that address, and the recipient's own client
//! asks for the picture. The composer fetches a copy of its own for the
//! writer to see, so a signature's logo draws.
//!
//! Only the writer's own lines are asked about. A picture inside a quote
//! came in with someone else's mail, and fetching it would tell whoever
//! hosts it that this person has read that message, which is the very thing
//! the reader's picture policy exists to keep quiet.

use std::time::Duration;

use futures::StreamExt;

/// The schemes a picture may be asked for over the network.
const SCHEMES: [&str; 2] = ["http", "https"];

/// The largest picture the composer will fetch to draw one.
pub const LIMIT: usize = 8 << 20;

/// How long the whole ask may take before the picture is left out.
pub const WAIT: Duration = Duration::from_secs(10);

/// Whether `src` names a picture that may be fetched and drawn. A body
/// carries pictures by `cid:` as well, which needs no asking, and takes
/// whatever a draft or a paste held, which is not always an address.
pub fn drawable(src: &str) -> bool {
    reqwest::Url::parse(src).is_ok_and(|url| SCHEMES.contains(&url.scheme()))
}

/// Whether `url` points at a machine on the public internet. A body can
/// name any address, and a mail link can open a composer with one in it, so
/// the composer never reaches into the writer's own network or machine for
/// a picture: loopback, private, link-local and unspecified addresses, and
/// `localhost`, are left out. A name that only resolves to such an address
/// is checked in [`fetch`], once it is looked up.
pub fn public(url: &reqwest::Url) -> bool {
    use std::net::IpAddr;
    match url.host() {
        None => false,
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name != "localhost" && !name.ends_with(".localhost") && !name.ends_with(".local")
        }
        Some(url::Host::Ipv4(ip)) => public_address(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => public_address(IpAddr::V6(ip)),
    }
}

/// Whether `ip` is an address of the public internet.
pub fn public_address(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                // Carrier-grade NAT, 100.64.0.0/10.
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => public_address(IpAddr::V4(v4)),
            None => {
                let first = ip.segments()[0];
                !(ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    // Unique local fc00::/7 and link-local fe80::/10.
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80)
            }
        },
    }
}

/// Lets tests serve a picture from this computer, which `fetch` otherwise
/// refuses.
#[cfg(any(test, feature = "fake"))]
pub static ALLOW_PRIVATE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn private_allowed() -> bool {
    #[cfg(any(test, feature = "fake"))]
    return ALLOW_PRIVATE.load(std::sync::atomic::Ordering::SeqCst);
    #[cfg(not(any(test, feature = "fake")))]
    false
}

/// The picture at `url`, read until [`LIMIT`] rather than to the end of
/// whatever the host decides to send. `None` when there is no copy to have:
/// the address is not one, the host refuses, the answer is not a picture or
/// is bigger than the limit, or nothing arrives within [`WAIT`].
pub async fn fetch(url: &str) -> Option<Vec<u8>> {
    if !drawable(url) {
        return None;
    }
    let parsed = reqwest::Url::parse(url).ok()?;
    if !private_allowed() && !public(&parsed) {
        return None;
    }
    // A name may point inside the writer's network: look it up first.
    if let Some(url::Host::Domain(name)) = parsed.host() {
        let port = parsed.port_or_known_default()?;
        let found = tokio::net::lookup_host((name, port)).await.ok()?;
        if found.into_iter().any(|addr| !public_address(addr.ip())) {
            return None;
        }
    }
    let client = reqwest::Client::builder()
        .user_agent(format!("penguin-mail/{}", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            // Three hops at most, none of them into a private address.
            if attempt.previous().len() >= 3 || (!private_allowed() && !public(attempt.url())) {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .timeout(WAIT)
        .build()
        .ok()?;
    let answer = client.get(url).send().await.ok()?;
    if !answer.status().is_success() {
        return None;
    }
    if answer
        .content_length()
        .is_some_and(|size| size > LIMIT as u64)
    {
        return None;
    }
    // A host may name any type it likes, so the bytes decide where they are
    // decoded: what arrives has to claim to be a picture at all.
    let picture = answer
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok())
        .is_some_and(|kind| kind.trim_start().starts_with("image/"));
    if !picture {
        return None;
    }
    let mut body = answer.bytes_stream();
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.ok()?;
        if bytes.len() + chunk.len() > LIMIT {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    (!bytes.is_empty()).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_only_asked_for_over_http() {
        for src in [
            "https://example.com/Logo.jpg",
            "http://192.0.2.1:8080/logo.png",
        ] {
            assert!(drawable(src), "{src}");
        }
        for src in [
            "cid:logo@mailrs",
            "file:///home/me/logo.png",
            "data:image/png;base64,AAAA",
            "ftp://files.example/logo.png",
            "logo.png",
            "/logo.png",
            "",
        ] {
            assert!(!drawable(src), "{src}");
        }
    }

    #[test]
    fn a_picture_inside_the_writers_network_is_never_asked_for() {
        for src in [
            "http://127.0.0.1/logo.png",
            "http://localhost:8080/logo.png",
            "http://printer.localhost/logo.png",
            "http://192.168.1.1/logo.png",
            "http://10.0.0.5/logo.png",
            "http://172.16.0.9/logo.png",
            "http://169.254.169.254/latest/meta-data",
            "http://100.64.0.1/logo.png",
            "http://[::1]/logo.png",
            "http://[fe80::1]/logo.png",
            "http://[fd00::1]/logo.png",
            "http://[::ffff:192.168.0.1]/logo.png",
            "http://router.local/logo.png",
        ] {
            let url = reqwest::Url::parse(src).unwrap();
            assert!(!public(&url), "{src}");
        }
        for src in [
            "https://example.com/Logo.jpg",
            "http://192.0.2.1:8080/logo.png",
            "http://[2001:db8::1]/logo.png",
        ] {
            let url = reqwest::Url::parse(src).unwrap();
            assert!(public(&url), "{src}");
        }
    }

    #[tokio::test]
    async fn a_picture_that_is_no_address_is_never_fetched() {
        for src in ["http://127.0.0.1:1/logo.png", "http://localhost/logo.png"] {
            assert!(fetch(src).await.is_none(), "{src}");
        }
        for src in ["cid:logo@mailrs", "file:///home/me/logo.png", ""] {
            assert!(fetch(src).await.is_none(), "{src}");
        }
    }
}
