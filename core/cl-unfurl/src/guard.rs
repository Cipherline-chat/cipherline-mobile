//! Which addresses a link preview may connect to (desktop `net-guard.ts`, plus the ranges `cl-sync::public_fetch` refuses).
//!
//! A link is chosen by whoever wrote the message, so the sender's phone must never be made to probe its own network:
//! loopback, RFC 1918, link-local (cloud metadata), CGNAT, ULA, multicast, unspecified, reserved and documentation
//! ranges are refused, and so is every IPv6 form that carries one of those IPv4 addresses (mapped, translated, NAT64,
//! 6to4, Teredo). The check runs on the ADDRESSES a name resolved to; `fetch.rs` then connects to exactly the vetted
//! address (the connection is pinned), so a DNS answer that changes between the check and the connect cannot swap in a
//! private one.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// May a connection be made to this address?
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => public_v4(v),
        IpAddr::V6(v) => public_v6(v),
    }
}

pub fn public_v4(v: Ipv4Addr) -> bool {
    let o = v.octets();
    !(o[0] == 0                                          // 0.0.0.0/8 "this network"
        || o[0] == 10                                    // 10/8
        || o[0] == 127                                   // loopback
        || (o[0] == 169 && o[1] == 254)                  // link-local + cloud metadata
        || (o[0] == 172 && (16..=31).contains(&o[1]))    // 172.16/12
        || (o[0] == 192 && o[1] == 168)                  // 192.168/16
        || (o[0] == 100 && (64..=127).contains(&o[1]))   // CGNAT 100.64/10
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)       // IETF protocol assignments
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)       // TEST-NET-1
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))   // benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)    // TEST-NET-2
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)     // TEST-NET-3
        || o[0] >= 224)                                  // multicast, reserved, broadcast
}

pub fn public_v6(v: Ipv6Addr) -> bool {
    let b = v.octets();
    let v4 = |i: usize| public_v4(Ipv4Addr::new(b[i], b[i + 1], b[i + 2], b[i + 3]));
    let zeros = |n: usize| b[..n].iter().all(|x| *x == 0);
    // ::/96 (unspecified, ::1, deprecated IPv4-compatible): judged as the embedded IPv4 (0.0.0.0/8 is refused).
    if zeros(12) { return v4(12); }
    // ::ffff:0:0/96 IPv4-mapped: the kernel connects these to the IPv4 address.
    if zeros(10) && b[10] == 0xff && b[11] == 0xff { return v4(12); }
    // ::ffff:0:0:0/96 IPv4-translated (SIIT).
    if zeros(8) && b[8] == 0xff && b[9] == 0xff && b[10] == 0 && b[11] == 0 { return v4(12); }
    // 64:ff9b::/96 NAT64 well-known prefix: reaches the embedded IPv4 through a gateway.
    if b[0] == 0 && b[1] == 0x64 && b[2] == 0xff && b[3] == 0x9b && b[4..12].iter().all(|x| *x == 0) { return v4(12); }
    // 64:ff9b:1::/48 local-use NAT64: network-specific, never public.
    if b[0] == 0 && b[1] == 0x64 && b[2] == 0xff && b[3] == 0x9b && b[4] == 0 && b[5] == 1 { return false; }
    // 2002::/16 6to4 embeds an IPv4 address in bytes 2..5.
    if b[0] == 0x20 && b[1] == 0x02 { return v4(2); }
    // 2001::/32 Teredo embeds an (obfuscated) IPv4 client: refuse outright.
    if b[0] == 0x20 && b[1] == 0x01 && b[2] == 0 && b[3] == 0 { return false; }
    // 2001:db8::/32 documentation.
    if b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0d && b[3] == 0xb8 { return false; }
    // 100::/64 discard-only.
    if b[0] == 0x01 && b[1] == 0 && b[2..8].iter().all(|x| *x == 0) { return false; }
    if b[0] == 0xfe && (b[1] & 0xc0) == 0x80 { return false; } // fe80::/10 link-local
    if b[0] == 0xfe && (b[1] & 0xc0) == 0xc0 { return false; } // fec0::/10 site-local (deprecated)
    if (b[0] & 0xfe) == 0xfc { return false; }                 // fc00::/7 unique-local
    if b[0] == 0xff { return false; }                          // ff00::/8 multicast
    true
}

/// A host NAME the guard refuses without asking DNS (an IP literal is judged by [`is_public_ip`]).
pub fn name_refused(host: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    h.is_empty() || h == "localhost" || h.ends_with(".localhost") || h.ends_with(".local") || h.ends_with(".internal") || h.ends_with(".lan") || h.ends_with(".home.arpa")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr { s.parse().unwrap() }

    #[test]
    fn private_loopback_linklocal_cgnat_ula_multicast_and_reserved_ranges_are_refused() {
        for bad in ["127.0.0.1", "127.8.8.8", "10.0.0.5", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "100.64.0.1", "100.127.255.254",
            "0.0.0.0", "0.1.2.3", "224.0.0.1", "239.255.255.250", "255.255.255.255", "240.0.0.1", "192.0.0.8", "192.0.2.1", "198.18.0.1", "198.19.255.255",
            "198.51.100.7", "203.0.113.9", "::1", "::", "fe80::1", "febf::1", "fc00::1", "fd12:3456::1", "ff02::1", "fec0::1", "2001:db8::1",
            "::ffff:127.0.0.1", "::ffff:10.1.2.3", "::ffff:169.254.169.254", "::ffff:0:10.0.0.1", "64:ff9b::7f00:1", "64:ff9b::a00:1", "64:ff9b:1::1",
            "2002:c0a8:0101::1", "2002:7f00:1::", "2001:0:4136:e378:8000:63bf:3fff:fdd2", "100::1", "::127.0.0.1", "::10.0.0.1"] {
            assert!(!is_public_ip(ip(bad)), "{bad} must be refused");
        }
    }

    #[test]
    fn ordinary_public_addresses_are_allowed() {
        for good in ["8.8.8.8", "1.1.1.1", "172.15.0.1", "172.32.0.1", "100.63.255.255", "100.128.0.1", "93.184.216.34", "198.20.0.1",
            "2606:4700:4700::1111", "2001:4860:4860::8888", "::ffff:8.8.8.8", "64:ff9b::808:808", "2002:808:808::1"] {
            assert!(is_public_ip(ip(good)), "{good} must be allowed");
        }
    }

    #[test]
    fn local_looking_names_are_refused_without_dns() {
        for bad in ["localhost", "LOCALHOST.", "a.localhost", "printer.local", "db.internal", "router.lan", "x.home.arpa", ""] {
            assert!(name_refused(bad), "{bad:?}");
        }
        for ok in ["example.com", "localhost.example.com", "internal.example.org"] {
            assert!(!name_refused(ok), "{ok}");
        }
    }
}
