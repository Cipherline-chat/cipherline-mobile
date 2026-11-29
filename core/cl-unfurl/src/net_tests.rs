//! The real transport over real sockets: what `PinnedNet` refuses (private addresses by literal, by DNS answer and by
//! redirect, non-https, too many redirects, slow servers) and what it sends (no cookies, referrer or credentials).
//! Every refusal test also asserts the private server saw NO connection: refused means "never connected", not "connected
//! and then ignored".
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::fetch::*;
use crate::guard::is_public_ip;

/// What a test server does with one request.
enum Act { Reply(Vec<u8>), Dribble { head: Vec<u8>, every: Duration }, Hang }

struct Srv { port: u16, hits: Arc<AtomicUsize>, heads: Arc<Mutex<Vec<String>>> }

async fn serve(bind: &str, script: impl Fn(&str, usize) -> Act + Send + Sync + 'static) -> Srv {
    let l = TcpListener::bind(format!("{bind}:0")).await.unwrap();
    let port = l.local_addr().unwrap().port();
    let (hits, heads) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Vec::new())));
    let (h2, hd2) = (hits.clone(), heads.clone());
    let script = Arc::new(script);
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            let n = h2.fetch_add(1, Ordering::SeqCst);
            let (script, hd) = (script.clone(), hd2.clone());
            tokio::spawn(async move {
                let mut head = Vec::new();
                let mut buf = [0u8; 1024];
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await { Ok(0) | Err(_) => return, Ok(k) => head.extend_from_slice(&buf[..k]) }
                }
                let head = String::from_utf8_lossy(&head).into_owned();
                hd.lock().unwrap().push(head.clone());
                match script(&head, n) {
                    Act::Reply(b) => { let _ = s.write_all(&b).await; }
                    Act::Dribble { head, every } => {
                        let _ = s.write_all(&head).await;
                        loop { tokio::time::sleep(every).await; if s.write_all(b"x").await.is_err() { break; } }
                    }
                    Act::Hang => tokio::time::sleep(Duration::from_secs(60)).await,
                }
            });
        }
    });
    Srv { port, hits, heads }
}

fn ok_html(body: &str) -> Vec<u8> { format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes() }
fn redirect(to: &str) -> Vec<u8> { format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nSet-Cookie: sid=1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into_bytes() }

/// The test policy: loopback 127.0.0.1 counts as "public" (so a local server can be reached); 127.0.0.2 stays private.
fn lo_public(ip: IpAddr) -> bool { ip == "127.0.0.1".parse::<IpAddr>().unwrap() || is_public_ip(ip) }

struct Dns(HashMap<&'static str, Vec<&'static str>>, AtomicUsize);
impl Resolver for Dns {
    fn resolve<'a>(&'a self, host: &'a str, _: u16) -> Boxed<'a, std::io::Result<Vec<IpAddr>>> {
        self.1.fetch_add(1, Ordering::SeqCst);
        let r = self.0.get(host).map(|v| v.iter().map(|a| a.parse().unwrap()).collect()).ok_or_else(|| std::io::Error::other("nxdomain"));
        Box::pin(async move { r })
    }
}

fn net(dns: &[(&'static str, &[&'static str])]) -> PinnedNet {
    PinnedNet::build(Arc::new(Dns(dns.iter().map(|(h, a)| (*h, a.to_vec())).collect(), AtomicUsize::new(0))), lo_public, true).unwrap()
}

fn text_opts(timeout_ms: u64) -> TextOpts<'static> {
    TextOpts { timeout: Duration::from_millis(timeout_ms), truncate: true, ..TextOpts::new("text/html", &["text/html"], HTML_MAX) }
}

#[tokio::test]
async fn ip_literals_localhost_and_non_https_are_refused_before_any_connection() {
    let local = serve("127.0.0.1", |_, _| Act::Reply(ok_html("hi"))).await;
    let strict = PinnedNet::new().unwrap(); // production policy: even 127.0.0.1 is private
    let p = local.port;
    for u in [format!("https://127.0.0.1:{p}/"), format!("https://localhost:{p}/"), "https://[::1]/".into(), format!("https://[::ffff:127.0.0.1]:{p}/"), "https://10.0.0.5/".into(),
        "https://192.168.1.1/".into(), "https://169.254.169.254/latest/meta-data/".into(), "https://100.64.0.1/".into(), "https://[fd00::1]/".into(), "https://printer.local/".into(),
        "https://0.0.0.0/".into(), "https://[::]/".into(), "https://224.0.0.1/".into()] {
        assert_eq!(fetch_text(&strict, &u, &text_opts(1000)).await.err(), Some(FetchError::Refused), "{u}");
    }
    for u in [format!("http://127.0.0.1:{p}/"), "ftp://example.com/".into(), "https://u:p@example.com/".into(), "file:///etc/passwd".into(), "".into(), format!("https://example.com/{}", "x".repeat(2100))] {
        assert_eq!(fetch_text(&strict, &u, &text_opts(1000)).await.err(), Some(FetchError::Invalid), "{u:?}");
    }
    assert_eq!(local.hits.load(Ordering::SeqCst), 0, "no connection reached the local server");
}

#[tokio::test]
async fn a_name_that_resolves_to_a_private_address_is_refused_even_when_another_answer_is_public() {
    let local = serve("127.0.0.2", |_, _| Act::Reply(ok_html("secret"))).await;
    let n = net(&[("private.test", &["127.0.0.2"]), ("mixed.test", &["93.184.216.34", "127.0.0.2"]), ("v6.test", &["::ffff:127.0.0.2"]), ("empty.test", &[])]);
    for h in ["private.test", "mixed.test", "v6.test", "empty.test"] {
        let url = format!("http://{h}:{}/", local.port);
        assert_eq!(fetch_text(&n, &url, &text_opts(1000)).await.err(), Some(FetchError::Refused), "{h}");
    }
    assert_eq!(fetch_text(&n, &format!("http://nxdomain.test:{}/", local.port), &text_opts(1000)).await.err(), Some(FetchError::Dns));
    assert_eq!(local.hits.load(Ordering::SeqCst), 0, "no connection was attempted to 127.0.0.2");
}

#[tokio::test]
async fn the_connection_is_pinned_to_the_vetted_address_not_looked_up_again() {
    let srv = serve("127.0.0.1", |_, _| Act::Reply(ok_html("pinned"))).await;
    let dns = Arc::new(Dns([("pin.test", vec!["127.0.0.1"])].into_iter().collect(), AtomicUsize::new(0)));
    let n = PinnedNet::build(dns.clone(), lo_public, true).unwrap();
    // `pin.test` exists nowhere in real DNS: the request can only have gone to the address we vetted.
    let r = fetch_text(&n, &format!("http://pin.test:{}/", srv.port), &text_opts(2000)).await.unwrap();
    assert_eq!(r.text, "pinned");
    assert_eq!(dns.1.load(Ordering::SeqCst), 1, "resolved once, vetted, and that answer is what was connected to");
    assert!(srv.heads.lock().unwrap()[0].to_ascii_lowercase().contains(&format!("host: pin.test:{}", srv.port)), "the Host header still names the site");
}

#[tokio::test]
async fn a_redirect_to_a_private_address_a_downgrade_or_a_bad_target_is_refused_at_that_hop() {
    let private = serve("127.0.0.2", |_, _| Act::Reply(ok_html("secret"))).await;
    let pp = private.port;
    let dns: &[(&str, &[&str])] = &[("a.test", &["127.0.0.1"]), ("priv.test", &["127.0.0.2"])];
    for (target, want) in [
        (format!("http://127.0.0.2:{pp}/admin"), FetchError::Refused),
        (format!("http://priv.test:{pp}/admin"), FetchError::Refused),
        ("http://10.0.0.5/".to_owned(), FetchError::Refused),
        ("http://169.254.169.254/latest/meta-data/".to_owned(), FetchError::Refused),
        ("http://[::1]/".to_owned(), FetchError::Refused),
        ("ftp://a.test/x".to_owned(), FetchError::BadRedirect),
        ("file:///etc/passwd".to_owned(), FetchError::BadRedirect),
        ("http://u:p@a.test/".to_owned(), FetchError::BadRedirect),
    ] {
        let t = target.clone();
        let hop = serve("127.0.0.1", move |_, _| Act::Reply(redirect(&t))).await;
        let got = fetch_text(&net(dns), &format!("http://a.test:{}/start", hop.port), &text_opts(2000)).await.err();
        assert_eq!(got, Some(want), "{target}");
        assert_eq!(hop.hits.load(Ordering::SeqCst), 1, "{target}: only the first hop was fetched");
    }
    assert_eq!(private.hits.load(Ordering::SeqCst), 0, "the private server never saw a connection");
    // An https -> http downgrade is refused in production policy (plain http is not allowed at all).
    let hop = serve("127.0.0.1", |_, _| Act::Reply(redirect("http://example.com/"))).await;
    let strict = PinnedNet::build(Arc::new(Dns(HashMap::new(), AtomicUsize::new(0))), lo_public, false).unwrap();
    assert_eq!(fetch_text(&strict, &format!("http://127.0.0.1:{}/", hop.port), &text_opts(1000)).await.err(), Some(FetchError::Invalid), "an http start is refused outright when http is not allowed");
}

#[tokio::test]
async fn at_most_five_redirects_are_followed() {
    let seen = Arc::new(AtomicUsize::new(0));
    let s2 = seen.clone();
    let srv = serve("127.0.0.1", move |_, _| { s2.fetch_add(1, Ordering::SeqCst); Act::Reply(redirect("/again")) }).await;
    let n = net(&[]);
    let url = format!("http://127.0.0.1:{}/", srv.port);
    assert_eq!(fetch_text(&n, &url, &text_opts(3000)).await.err(), Some(FetchError::TooManyRedirects));
    assert_eq!(seen.load(Ordering::SeqCst), 6, "the first request + 5 followed hops, then refused");
    // Positive control: a chain of exactly five redirects still arrives.
    let k = Arc::new(AtomicUsize::new(0));
    let k2 = k.clone();
    let srv = serve("127.0.0.1", move |_, _| if k2.fetch_add(1, Ordering::SeqCst) < 5 { Act::Reply(redirect("/next")) } else { Act::Reply(ok_html("arrived")) }).await;
    assert_eq!(fetch_text(&n, &format!("http://127.0.0.1:{}/", srv.port), &text_opts(3000)).await.unwrap().text, "arrived");
}

#[tokio::test]
async fn no_cookie_referrer_or_credentials_are_sent_and_the_request_is_a_plain_stock_get() {
    let hop = Arc::new(AtomicUsize::new(0));
    let h2 = hop.clone();
    let srv = serve("127.0.0.1", move |_, _| if h2.fetch_add(1, Ordering::SeqCst) == 0 { Act::Reply(redirect("/two")) } else { Act::Reply(ok_html("ok")) }).await;
    fetch_text(&net(&[]), &format!("http://127.0.0.1:{}/one?secret=1", srv.port), &text_opts(2000)).await.unwrap();
    let heads = srv.heads.lock().unwrap().clone();
    assert_eq!(heads.len(), 2);
    for h in &heads {
        let l = h.to_ascii_lowercase();
        for banned in ["cookie:", "referer:", "authorization:", "x-cipherline", "proxy-authorization:"] { assert!(!l.contains(banned), "{banned} in {h}"); }
        assert!(l.contains("accept-encoding: identity"));
        assert!(h.contains(&format!("User-Agent: {UA}")) || l.contains(&format!("user-agent: {}", UA.to_ascii_lowercase())));
        assert!(h.starts_with("GET /"));
    }
}

#[tokio::test]
async fn a_body_past_the_cap_is_cut_and_a_declared_oversize_is_refused_when_not_truncating() {
    let big = "a".repeat(700 * 1024);
    let b2 = big.clone();
    let srv = serve("127.0.0.1", move |_, _| Act::Reply(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nConnection: close\r\n\r\n{b2}").into_bytes())).await;
    let n = net(&[]);
    let r = fetch_text(&n, &format!("http://127.0.0.1:{}/", srv.port), &text_opts(3000)).await.unwrap();
    assert_eq!((r.text.len(), r.truncated), (HTML_MAX, true));
    let strict_cap = TextOpts { truncate: false, max_bytes: 64 * 1024, ..text_opts(3000) };
    assert_eq!(fetch_text(&n, &format!("http://127.0.0.1:{}/", srv.port), &strict_cap).await.err(), Some(FetchError::TooLarge), "streamed past the cap");
    let declared = serve("127.0.0.1", |_, _| Act::Reply(format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\nabc", IMAGE_MAX + 1).into_bytes())).await;
    assert_eq!(fetch_image(&n, &format!("http://127.0.0.1:{}/a.png", declared.port), None).await.err(), Some(FetchError::TooLarge));
}

#[tokio::test]
async fn a_server_that_dribbles_or_never_answers_is_cut_off_over_a_real_socket() {
    let n = net(&[]);
    let slow = serve("127.0.0.1", |_, _| Act::Dribble { head: b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\r\n".to_vec(), every: Duration::from_millis(80) }).await;
    let t0 = Instant::now();
    assert_eq!(fetch_text(&n, &format!("http://127.0.0.1:{}/", slow.port), &text_opts(500)).await.err(), Some(FetchError::Timeout), "slowloris");
    assert!(t0.elapsed() < Duration::from_millis(1500), "{:?}", t0.elapsed());
    let hang = serve("127.0.0.1", |_, _| Act::Hang).await;
    let t0 = Instant::now();
    assert_eq!(fetch_text(&n, &format!("http://127.0.0.1:{}/", hang.port), &text_opts(500)).await.err(), Some(FetchError::Timeout), "no response headers");
    assert!(t0.elapsed() < Duration::from_millis(1500), "{:?}", t0.elapsed());
}

#[tokio::test]
async fn a_providers_host_policy_is_checked_on_every_hop_before_connecting() {
    let evil = serve("127.0.0.1", |_, _| Act::Reply(ok_html("evil"))).await;
    let e = evil.port;
    let first = serve("127.0.0.1", move |_, _| Act::Reply(redirect(&format!("http://other.test:{e}/")))).await;
    let n = net(&[("good.test", &["127.0.0.1"]), ("other.test", &["127.0.0.1"])]);
    let only_good = |h: &str| h == "good.test";
    let opts = TextOpts { host_allowed: Some(&only_good), ..text_opts(2000) };
    assert_eq!(fetch_text(&n, &format!("http://good.test:{}/", first.port), &opts).await.err(), Some(FetchError::HostNotAllowed));
    assert_eq!(evil.hits.load(Ordering::SeqCst), 0);
}
