//! A guarded fetcher for URLs a PEER chose (an image link in a message): the request must stay on the public internet.
//!
//! Refused, at connect time and again after every redirect: loopback, RFC 1918, link-local, CGNAT (100.64/10), ULA, multicast,
//! unspecified and documentation / reserved ranges (security audit F-05). The check runs on the ADDRESSES a name resolved to
//! (the resolver below), so a public-looking name that points at 127.0.0.1 or 192.168.x.x is refused, and on IP-literal hosts
//! (which never reach a resolver). An https -> http redirect is refused. The body is streamed under a hard byte cap.
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

use cl_net::reqwest::dns::{Addrs, Name, Resolve, Resolving};
use cl_net::reqwest::redirect::{Attempt, Policy};

/// Most redirects followed.
const MAX_HOPS: usize = 3;

/// Whether an address is one a peer-chosen URL may be fetched from: global unicast only.
pub fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => public_v4(v),
        IpAddr::V6(v) => public_v6(v),
    }
}

fn public_v4(v: Ipv4Addr) -> bool {
    let o = v.octets();
    !(v.is_unspecified()
        || v.is_loopback()
        || v.is_private()
        || v.is_link_local()
        || v.is_broadcast()
        || v.is_multicast()
        || o[0] == 0                                   // 0.0.0.0/8 "this network"
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64) // 100.64.0.0/10 CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)     // 192.0.0.0/24 IETF protocol assignments
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)     // TEST-NET-1
        || (o[0] == 198 && (o[1] & 0b1111_1110) == 18) // 198.18.0.0/15 benchmarking
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)  // TEST-NET-2
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)   // TEST-NET-3
        || o[0] >= 240)                                // 240.0.0.0/4 reserved
}

fn public_v6(v: Ipv6Addr) -> bool {
    if let Some(m) = v.to_ipv4_mapped() {
        return public_v4(m);
    }
    let s = v.segments();
    // 64:ff9b::/96 (NAT64) and ::/96 (v4-compatible) embed an IPv4 address: judge that.
    if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] || s[..6] == [0, 0, 0, 0, 0, 0] {
        let o = [(s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8];
        return public_v4(Ipv4Addr::from(o));
    }
    !(v.is_unspecified()
        || v.is_loopback()
        || v.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00                   // fc00::/7 ULA
        || (s[0] & 0xffc0) == 0xfe80                   // fe80::/10 link-local
        || (s[0] & 0xffc0) == 0xfec0                   // fec0::/10 site-local (deprecated)
        || (s[0] == 0x2001 && s[1] == 0x0db8)          // documentation
        || s[0] == 0x2002 && !public_v4(Ipv4Addr::from([(s[1] >> 8) as u8, s[1] as u8, (s[2] >> 8) as u8, s[2] as u8]))) // 6to4 of a private v4
}

/// A URL's host: refuse an IP literal that is not public (a literal never goes through the resolver).
fn host_allowed(u: &url::Url) -> bool {
    match u.host() {
        Some(url::Host::Ipv4(v)) => public_v4(v),
        Some(url::Host::Ipv6(v)) => public_v6(v),
        Some(url::Host::Domain(d)) => !d.is_empty() && d != "localhost" && !d.ends_with(".localhost") && !d.ends_with(".local") && !d.ends_with(".internal"),
        None => false,
    }
}

/// May a redirect from `prev` to `next` be followed (having already followed `hops` of them)?
pub fn redirect_allowed(prev: &url::Url, next: &url::Url, hops: usize) -> bool {
    if hops >= MAX_HOPS { return false; }
    match (prev.scheme(), next.scheme()) {
        ("https", "https") | ("http", "http") | ("http", "https") => {}
        _ => return false, // https -> http (or anything else) is a downgrade
    }
    next.username().is_empty() && next.password().is_none() && host_allowed(next)
}

fn policy() -> Policy {
    Policy::custom(|a: Attempt| {
        let ok = a.previous().last().is_some_and(|prev| redirect_allowed(prev, a.url(), a.previous().len()));
        if ok { a.follow() } else { a.stop() }
    })
}

/// Resolves with the system resolver and drops every address a peer must not make us connect to. No public address left = error.
struct PublicOnly;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let addrs = tokio::task::spawn_blocking(move || (host.as_str(), 0u16).to_socket_addrs().map(|i| i.collect::<Vec<SocketAddr>>()))
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)??;
            let ok: Vec<SocketAddr> = addrs.into_iter().filter(|a| is_public_ip(a.ip())).collect();
            if ok.is_empty() {
                return Err("refusing a non-public address".into());
            }
            Ok(Box::new(ok.into_iter()) as Addrs)
        })
    }
}

/// The client for peer-chosen URLs: no referer, 3 guarded redirects, public addresses only.
pub fn guarded_client() -> Result<cl_net::reqwest::Client, String> {
    let tls = cl_net::tls::client_config(None, &["h2", "http/1.1"]).map_err(|e| e.to_string())?;
    cl_net::reqwest::Client::builder()
        .tls_backend_preconfigured((*tls).clone())
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(policy())
        .referer(false)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

/// [`guarded_client`] for what a READER loads by itself (link-embed images, security audit N-01): https ONLY on every hop (a first hop or a
/// redirect to http is refused: the Rust core's sockets are not covered by the platforms' cleartext rules), public addresses only, and
/// every redirect hop must ALSO pass `hop_ok` (the known-media-CDN allow-list for an image that loads without a tap).
pub fn guarded_https_client(hop_ok: fn(&url::Url) -> bool) -> Result<cl_net::reqwest::Client, String> {
    let tls = cl_net::tls::client_config(None, &["h2", "http/1.1"]).map_err(|e| e.to_string())?;
    let policy = Policy::custom(move |a: Attempt| {
        let ok = a.url().scheme() == "https" && a.previous().last().is_some_and(|prev| prev.scheme() == "https" && redirect_allowed(prev, a.url(), a.previous().len())) && hop_ok(a.url());
        if ok { a.follow() } else { a.stop() }
    });
    cl_net::reqwest::Client::builder()
        .tls_backend_preconfigured((*tls).clone())
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(policy)
        .referer(false)
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| e.to_string())
}

/// [`guarded_client`] that follows NO redirect itself, for a caller that judges every hop (link-embed media: each hop must
/// also be on the provider's own hosts). Public addresses only, no referer; no overall timeout (a video streams for minutes;
/// the caller applies an idle timeout).
pub fn guarded_client_manual_redirects() -> Result<cl_net::reqwest::Client, String> {
    let tls = cl_net::tls::client_config(None, &["h2", "http/1.1"]).map_err(|e| e.to_string())?;
    cl_net::reqwest::Client::builder()
        .tls_backend_preconfigured((*tls).clone())
        .dns_resolver(Arc::new(PublicOnly))
        .redirect(Policy::none())
        .referer(false)
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())
}

/// Is a URL one a guarded fetch may go to at all (http(s), no userinfo, not a private literal / local name)?
pub fn url_allowed(u: &url::Url) -> bool {
    matches!(u.scheme(), "http" | "https") && u.username().is_empty() && u.password().is_none() && host_allowed(u)
}

/// GET `url` with the guards above and read at most `max` bytes (a longer declared length is refused up front, a longer stream
/// is cut off mid-flight). Returns the body and its `Content-Type`; any failure is `None`.
pub async fn fetch_capped(client: &cl_net::reqwest::Client, url: &str, max: usize) -> Option<(Vec<u8>, String)> {
    let u = url::Url::parse(url).ok()?;
    if !matches!(u.scheme(), "http" | "https") || !u.username().is_empty() || u.password().is_some() || !host_allowed(&u) {
        return None;
    }
    read_capped(client, u, max).await
}

/// The streaming half of [`fetch_capped`] (the URL has already been judged).
async fn read_capped(client: &cl_net::reqwest::Client, u: url::Url, max: usize) -> Option<(Vec<u8>, String)> {
    let mut resp = client.get(u).send().await.ok()?;
    if !resp.status().is_success() || resp.content_length().is_some_and(|n| n as usize > max) {
        return None;
    }
    let ctype = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let mut out = Vec::with_capacity((resp.content_length().unwrap_or(0) as usize).min(1024 * 1024));
    while let Some(chunk) = resp.chunk().await.ok()? {
        if out.len() + chunk.len() > max {
            return None;
        }
        out.extend_from_slice(&chunk);
    }
    Some((out, ctype))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn ip(s: &str) -> IpAddr { s.parse().unwrap() }
    fn url(s: &str) -> url::Url { url::Url::parse(s).unwrap() }

    #[test]
    fn private_loopback_linklocal_cgnat_and_ula_addresses_are_refused() {
        for bad in ["127.0.0.1", "127.8.8.8", "10.0.0.5", "172.16.0.1", "172.31.255.255", "192.168.1.1", "169.254.169.254", "100.64.0.1", "100.127.255.254",
            "0.0.0.0", "224.0.0.1", "255.255.255.255", "192.0.2.1", "198.18.0.1", "240.0.0.1", "::1", "::", "fe80::1", "fc00::1", "fd12:3456::1",
            "ff02::1", "::ffff:127.0.0.1", "::ffff:10.1.2.3", "64:ff9b::7f00:1", "2001:db8::1", "fec0::1", "2002:c0a8:0101::1"] {
            assert!(!is_public_ip(ip(bad)), "{bad} must be refused");
        }
        for good in ["8.8.8.8", "1.1.1.1", "172.15.0.1", "172.32.0.1", "100.63.255.255", "100.128.0.1", "93.184.216.34", "2606:4700:4700::1111", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
            assert!(is_public_ip(ip(good)), "{good} must be allowed");
        }
    }

    #[test]
    fn redirects_stay_on_https_and_public_hosts() {
        let from = url("https://media.tenor.com/a.gif");
        assert!(redirect_allowed(&from, &url("https://cdn.example.com/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("http://cdn.example.com/a.gif"), 0), "https -> http downgrade");
        assert!(!redirect_allowed(&from, &url("https://127.0.0.1/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("https://[::1]/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("https://192.168.1.1/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("https://localhost/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("https://u:p@cdn.example.com/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("ftp://cdn.example.com/a.gif"), 0));
        assert!(!redirect_allowed(&from, &url("https://cdn.example.com/a.gif"), 3), "hop limit");
    }

    /// A local server counts connections; 127.0.0.1 is exactly what the guard must never reach.
    async fn counting_server(reply: Vec<u8>) -> (u16, Arc<std::sync::atomic::AtomicUsize>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                h.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let reply = reply.clone();
                tokio::spawn(async move { let mut b = [0u8; 2048]; let _ = s.read(&mut b).await; let _ = s.write_all(&reply).await; });
            }
        });
        (port, hits)
    }

    #[tokio::test]
    async fn a_loopback_literal_and_a_name_that_resolves_to_loopback_are_never_connected_to() {
        let (port, hits) = counting_server(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc".to_vec()).await;
        let c = guarded_client().unwrap();
        assert!(fetch_capped(&c, &format!("http://127.0.0.1:{port}/a.png"), 1024).await.is_none());
        // `localhost` is refused by name; use the resolver itself for a name the OS resolves to 127.0.0.1 too
        assert!(fetch_capped(&c, &format!("http://localhost:{port}/a.png"), 1024).await.is_none());
        let r = PublicOnly.resolve("localhost".parse().unwrap()).await;
        assert!(r.is_err(), "the resolver drops loopback answers");
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 0, "no connection reached the private server");
    }

    #[tokio::test]
    async fn the_body_is_cut_at_the_cap_and_an_in_cap_body_downloads() {
        // Loopback test servers: `read_capped` skips the address judgement (that is `fetch_capped`'s job, tested above).
        let c = guarded_client().unwrap();
        let (port, _) = counting_server(b"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec()).await;
        let u = url(&format!("http://127.0.0.1:{port}/x.png"));
        let (body, ctype) = read_capped(&c, u.clone(), 1024).await.unwrap();
        assert_eq!((body.as_slice(), ctype.as_str()), (&b"hello"[..], "image/png"));
        assert!(read_capped(&c, u, 4).await.is_none(), "declared length over the cap is refused");
        // no Content-Length: the stream is cut off at the cap
        let (port, _) = counting_server([b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".as_slice(), &vec![b'x'; 300_000]].concat()).await;
        assert!(read_capped(&c, url(&format!("http://127.0.0.1:{port}/x.png")), 100_000).await.is_none());
        assert_eq!(read_capped(&c, url(&format!("http://127.0.0.1:{port}/x.png")), 400_000).await.unwrap().0.len(), 300_000);
    }
}
