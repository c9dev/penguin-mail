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
                // "This network" 0.0.0.0/8 and the reserved 240.0.0.0/4.
                || a == 0
                || a >= 240
                // Carrier-grade NAT, 100.64.0.0/10, and benchmarking,
                // 198.18.0.0/15.
                || (a == 100 && (64..128).contains(&b))
                || (a == 198 && (18..20).contains(&b)))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => public_address(IpAddr::V4(v4)),
            None => {
                let seg = ip.segments();
                let first = seg[0];
                // An IPv4 address carried inside the IPv6 one: NAT64
                // 64:ff9b::/96, 6to4 2002::/16 and the old IPv4-compatible
                // ::a.b.c.d. Whatever the IPv4 rules refuse stays refused.
                let embedded = if seg[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || seg[..6] == [0; 6] {
                    Some(std::net::Ipv4Addr::new(
                        (seg[6] >> 8) as u8,
                        seg[6] as u8,
                        (seg[7] >> 8) as u8,
                        seg[7] as u8,
                    ))
                } else if first == 0x2002 {
                    Some(std::net::Ipv4Addr::new(
                        (seg[1] >> 8) as u8,
                        seg[1] as u8,
                        (seg[2] >> 8) as u8,
                        seg[2] as u8,
                    ))
                } else {
                    None
                };
                if let Some(v4) = embedded
                    && !public_address(IpAddr::V4(v4))
                {
                    return false;
                }
                !(ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    // Unique local fc00::/7, link-local fe80::/10 and the
                    // retired site-local fec0::/10.
                    || (first & 0xfe00) == 0xfc00
                    || (first & 0xffc0) == 0xfe80
                    || (first & 0xffc0) == 0xfec0
                    // Teredo 2001::/32 hides an IPv4 address too.
                    || (first == 0x2001 && seg[1] == 0))
            }
        },
    }
}

/// Looks names up and keeps only the public addresses, so a connection can
/// never be made to one inside the writer's network, whichever name led to
/// it. The check sits at the lookup the connection itself uses, which leaves
/// no gap between checking and connecting.
struct PublicOnly;

impl reqwest::dns::Resolve for PublicOnly {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let kept: Vec<std::net::SocketAddr> = found
                .filter(|addr| private_allowed() || public_address(addr.ip()))
                .collect();
            if kept.is_empty() {
                return Err("no public address".into());
            }
            Ok(Box::new(kept.into_iter()) as reqwest::dns::Addrs)
        })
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
    // A name is looked up by `PublicOnly` at connect time, for this request
    // and for every redirect, so a name that answers differently the second
    // time cannot lead into the writer's network.
    let client = reqwest::Client::builder()
        .dns_resolver(std::sync::Arc::new(PublicOnly))
        // A proxy would look the name up itself, past `PublicOnly`. Behind
        // one a picture is left out rather than fetched unchecked.
        .no_proxy()
        .user_agent(format!("penguin-mail/{}", env!("CARGO_PKG_VERSION")))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            // Three hops at most, none of them into a private address. The
            // address asked for first counts among the previous ones.
            if attempt.previous().len() > 3 || (!private_allowed() && !public(attempt.url())) {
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
            "http://0.1.2.3/logo.png",
            "http://198.18.0.1/logo.png",
            "http://240.0.0.1/logo.png",
            "http://[::1]/logo.png",
            "http://[fe80::1]/logo.png",
            "http://[fd00::1]/logo.png",
            "http://[::ffff:192.168.0.1]/logo.png",
            "http://[64:ff9b::c0a8:1]/logo.png",
            "http://[2002:c0a8:0101::1]/logo.png",
            "http://[::c0a8:1]/logo.png",
            "http://[fec0::1]/logo.png",
            "http://[2001:0:4136:e378::1]/logo.png",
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
    async fn a_name_that_leads_into_the_writers_network_is_not_connected_to() {
        use reqwest::dns::Resolve;
        // `localhost` stands for any name whose lookup answers a private
        // address, such as one rebinding after it was first checked.
        let name: reqwest::dns::Name = "localhost".parse().unwrap();
        assert!(PublicOnly.resolve(name).await.is_err());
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
