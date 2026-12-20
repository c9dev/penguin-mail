//! Which network addresses a fetch of a web page or a calendar link may reach.

use std::net::{IpAddr, Ipv4Addr};

/// Whether an address belongs to this computer, a private network, or a
/// range no public web page lives on.
pub fn is_local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => local_v4(v4),
        IpAddr::V6(v6) => {
            let segments = v6.segments();
            let [a, b, c, d, e, f, ..] = segments;
            let low_v4 = || {
                let [.., g, h] = segments;
                Ipv4Addr::new((g >> 8) as u8, g as u8, (h >> 8) as u8, h as u8)
            };
            if let Some(v4) = v6.to_ipv4_mapped() {
                return local_v4(v4);
            }
            // NAT64 (64:ff9b::/96) and the old IPv4-compatible form
            // (::/96) carry an IPv4 address in their last 32 bits, and a
            // gateway or the system may route them there.
            let nat64 = [a, b, c, d, e, f] == [0x64, 0xff9b, 0, 0, 0, 0];
            let compatible = [a, b, c, d, e, f] == [0; 6];
            if (nat64 || compatible) && local_v4(low_v4()) {
                return true;
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                // Unique local (fc00::/7), link-local (fe80::/10) and the
                // old site-local (fec0::/10).
                || a & 0xfe00 == 0xfc00
                || a & 0xffc0 == 0xfe80
                || a & 0xffc0 == 0xfec0
        }
    }
}

fn local_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        // "This network", 0.0.0.0/8, which Linux treats as this computer.
        || a == 0
        // Reserved, 240.0.0.0/4.
        || a >= 240
        // Carrier-grade NAT, 100.64.0.0/10, which some home networks use.
        || (a == 100 && (64..128).contains(&b))
}
