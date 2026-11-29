//! phone-battery-keys: the owner's 2026-11-25 delivery log, replayed against a fake server. Each test drives the burst PATTERN of the log
//! (the same passes triggered again and again while the server says "not now") and counts what reaches the server and the log.
//! On `agent/channel-blank` alone every one of these fails: that branch made ONE pass stop at the first refusal, but nothing told the
//! NEXT pass (a nudge, a push, a timer, the next server of a reconnect), so each asked the same route again and logged it again.
use std::sync::{Arc, Mutex};

use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::key_owed::tests::{bundle, count, hold};
use crate::key_pacing::tests::engine_on;

type Log = Arc<Mutex<Vec<String>>>;

/// `key_pacing::tests::serve`, but a 429 (or any reply whose body names `"ra"`) carries `Retry-After: 20` like the real API's key routes do (so cl-net does not wait it out
/// in line, and the server's own word is what the cool-down honours).
pub(crate) async fn serve_ra(log: Log, route: impl Fn(&str, &str, usize) -> (u16, String) + Send + Sync + 'static) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let route = Arc::new(route);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let (log, route) = (log.clone(), route.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 65536];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let nth = { let mut l = log.lock().unwrap(); l.push(format!("{m} {p}")); l.iter().filter(|x| x.ends_with(&p) && x.starts_with(&m)).count() };
                let (code, body) = route(&m, &p, nth);
                let extra = if code == 429 || body.contains("\"ra\"") { "Retry-After: 20\r\n" } else { "" };
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}

/// Sum of the repeat counts of this process's delivery-log rows whose text contains `needle` (rows collapse identical lines).
fn logged(kind: &str, needle: &str) -> u32 {
    crate::diagnostics::delivery_entries().iter().filter(|d| d.kind == kind && d.message.contains(needle)).map(|d| d.count).sum()
}

fn open_requests(prefix: &'static str) -> impl Fn(&str) -> String + Send + Sync + 'static {
    let n = std::sync::atomic::AtomicUsize::new(0);
    move |_server| {
        // A fresh request id per listing (the delivery ledger is process-wide and a second pass must not be deduped away).
        let k = n.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        format!("[{}]", (1..=3).map(|i| format!(r#"{{"request_id":"{prefix}r{k}-{i}","channel_id":"{prefix}{i}","requester_user_id":"u2","requester_device_id":"dev-9","created_at":"t","epochs":[2,1]}}"#)).collect::<Vec<_>>().join(","))
    }
}

/// THE `viewers` PATTERN, serve side. A holder is nudged / pushed / timed again and again while `/viewers` answers 429.
/// Before: every pass listed the open requests and asked `/viewers` again, however many had just been refused.
#[tokio::test(flavor = "multi_thread")]
async fn serve_passes_after_a_429_on_viewers_make_no_request_until_the_block_ends() {
    let log: Log = Arc::new(Mutex::new(vec![]));
    let listing = open_requests("pbs");
    let dev = bundle("dev-9");
    let port = serve_ra(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("key-requests/pending") => (200, listing(x)),
        ("GET", x) if x.ends_with("/viewers") => (429, r#"{"message":"slow down"}"#.into()),
        ("GET", x) if x.contains("/members/u2/devices") => (200, json!([dev.clone()]).to_string()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    for i in 1..=3 { hold(&e, &format!("pbs{i}"), &[1, 2]); }
    // Eight triggers one after another: `server:key_requested` frames, nudges, the 5-minute timer, the jittered continuation.
    for _ in 0..8 { let _ = e.serve_key_requests("s").await; }
    eprintln!("[battery] serve x8 after a 429: viewers={} pending-lists={}", count(&log, "/viewers"), count(&log, "key-requests/pending"));
    assert_eq!(count(&log, "/viewers"), 1, "one refused viewers list; the other seven passes were held off (it was eight)");
    assert_eq!(count(&log, "key-requests/pending"), 1, "and they did not even list the open requests (it was eight)");
    assert_eq!(count(&log, "POST"), 0, "nothing was refused or served on a guess");
    assert!(e.cooldown_remaining_ms() > 15_000, "the block honours the server's Retry-After: {} ms", e.cooldown_remaining_ms());
}

/// A reconnect starts a serve pass for EVERY server at once. Before: all of them listed and asked `/viewers` (12 requests); the first
/// refusal arrived after they were all on the wire. Now at most `PASSES_IN_FLIGHT` make their first request before the block is known.
#[tokio::test(flavor = "multi_thread")]
async fn a_reconnect_serving_twelve_servers_at_once_asks_viewers_a_few_times_not_twelve() {
    let log: Log = Arc::new(Mutex::new(vec![]));
    let listing = open_requests("pbc");
    let dev = bundle("dev-9");
    let port = serve_ra(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("key-requests/pending") => (200, listing(x)),
        ("GET", x) if x.ends_with("/viewers") => { std::thread::sleep(std::time::Duration::from_millis(60)); (429, "{}".into()) }
        ("GET", x) if x.contains("/members/u2/devices") => (200, json!([dev.clone()]).to_string()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    for i in 1..=3 { hold(&e, &format!("pbc{i}"), &[1, 2]); }
    let passes: Vec<_> = (0..12).map(|i| { let e = e.clone(); tokio::spawn(async move { let _ = e.serve_key_requests(&format!("s{i}")).await; }) }).collect();
    for p in passes { p.await.unwrap(); }
    let v = count(&log, "/viewers");
    eprintln!("[battery] 12 servers serve at once: viewers={v} pending-lists={}", count(&log, "key-requests/pending"));
    assert!((1..=crate::key_cooldown::PASSES_IN_FLIGHT).contains(&v), "viewers asked {v} times for 12 servers (it was 12)");
    assert!(count(&log, "key-requests/pending") <= crate::key_cooldown::PASSES_IN_FLIGHT, "{}", count(&log, "key-requests/pending"));
}

/// The same refusal must also hold off the OTHER key pass: a pull right after a refused serve pass asks nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_refusal_seen_by_one_kind_of_key_pass_holds_the_other_off_too() {
    let log: Log = Arc::new(Mutex::new(vec![]));
    let listing = open_requests("pbx");
    let dev = bundle("dev-9");
    let port = serve_ra(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("key-requests/pending") => (200, listing(x)),
        ("GET", x) if x.ends_with("/viewers") => (429, "{}".into()),
        ("GET", x) if x.contains("/members/u2/devices") => (200, json!([dev.clone()]).to_string()),
        _ => (200, "[]".into()),
    }).await;
    let e = engine_on(port);
    for i in 1..=3 { hold(&e, &format!("pbx{i}"), &[1, 2]); }
    let _ = e.serve_key_requests("s").await;
    let out = e.pull_channel_keys("s").await.unwrap();
    eprintln!("[battery] pull right after a refused serve pass: channel-keys listings={}", count(&log, "channel-keys/pending"));
    assert_eq!(out.deferred, 1, "held off, and told so (a follow-up is scheduled)");
    assert_eq!(count(&log, "channel-keys/pending"), 0, "the pull made no request");
    // The push wake pass is NOT held off (a notification must not wait on a back-off earned by a screen-only pass).
    let out = e.pull_channel_keys_ungated("s").await.unwrap();
    assert_eq!(out.deferred, 0);
    assert_eq!(count(&log, "channel-keys/pending"), 1, "the wake pass's pull goes out");
    let _ = e.serve_key_requests_ungated("s").await;
    assert_eq!(count(&log, "key-requests/pending"), 2, "and so does its serve step");
}

/// unread_fetch: 24 servers failing together (log: 24 lines in 20 ms). Before: one request and one log line per server, again
/// for the retry. Now: the first few fail, the rest are not tried, ONE line per pass, one retry that waits out the block.
#[tokio::test(flavor = "multi_thread")]
async fn twenty_four_servers_failing_together_are_one_failure_and_one_scheduled_retry() {
    let log: Log = Arc::new(Mutex::new(vec![]));
    let servers = json!((0..24).map(|i| json!({ "server_id": format!("pbu{i}"), "name": "S" })).collect::<Vec<_>>()).to_string();
    let port = serve_ra(log.clone(), move |m, p, _| {
        if m != "GET" { return (200, "{}".into()); }
        if p.contains("/unread") { return (503, "{}".into()); }
        if p.ends_with("/servers") { return (200, servers.clone()); }
        (200, "[]".into())
    }).await;
    let e = engine_on(port);
    e.refresh_servers().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await; // the key passes refresh_servers started
    let rows_before = logged("unread_fetch", "unread counts could not be read");
    let n0 = count(&log, "/unread");
    e.reconcile_delivery("open").await;
    // The scheduled retry (compressed in tests).
    tokio::time::sleep(std::time::Duration::from_millis(900)).await;
    let reqs = count(&log, "/unread") - n0;
    let lines = logged("unread_fetch", "unread counts could not be read") - rows_before;
    eprintln!("[battery] 24 servers, counts 503: unread requests={reqs} log lines={lines}");
    assert!(reqs <= 2 * crate::delivery_reconcile::tests_servers_in_flight(), "unread requests for the pass + its one retry: {reqs} (it was 24 + 24)");
    assert!(lines <= 4, "log lines for the pass + its retry: {lines} (it was 48)");
}

/// The ask queue: after a batch ask fails with "not now" the next server's batch is held off, not sent 1.1 s later.
#[tokio::test(flavor = "multi_thread")]
async fn queued_key_asks_wait_out_a_refusal_instead_of_sending_the_next_servers_batch() {
    use crate::key_prefetch::{Priority, QueuedAsk};
    let log: Log = Arc::new(Mutex::new(vec![]));
    let port = serve_ra(log.clone(), move |m, p, _| {
        if m == "POST" && p.contains("key-request") { return (503, r#"{"ra":1}"#.into()); }
        if p.ends_with("/servers") { return (200, json!((0..6).map(|i| json!({ "server_id": format!("pba{i}"), "name": "S" })).collect::<Vec<_>>()).to_string()); }
        (200, "[]".into())
    }).await;
    let e = engine_on(port);
    e.refresh_servers().await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    e.prefetch_state(|s| {
        for sv in 0..6 { for c in 0..3 { s.queue.enqueue(QueuedAsk::new(&format!("pba{sv}"), &format!("pba{sv}c{c}"), Priority::Keyless, Some(2), None)); } }
    });
    e.kick_ask_worker_for_tests();
    tokio::time::sleep(std::time::Duration::from_millis(3_600)).await;
    let posts = count(&log, "POST");
    eprintln!("[battery] 6 servers x 3 queued asks, batch refused: POSTs in 3.6 s={posts}");
    assert_eq!(posts, 1, "one refused batch, then silence while the server says not now (1.1 s spacing alone sent {posts} in 3.6 s)");
}

/// bg-wake-4: "backgrounded = minimal wake pass only, no key serve". `server:key_requested` while the socket is still open in the grace
/// period after the app is put away used to start a serve pass anyway; the foreground makes the skipped pass up.
#[tokio::test(flavor = "multi_thread")]
async fn a_key_request_frame_while_backgrounded_starts_no_serve_pass_and_the_foreground_makes_it_up() {
    use std::sync::atomic::Ordering::Relaxed;
    let log: Log = Arc::new(Mutex::new(vec![]));
    let port = serve_ra(log.clone(), |_, _, _| (200, "[]".into())).await;
    let e = engine_on(port);
    e.bg_gate.store(true, Relaxed);
    e.in_background.store(true, Relaxed);
    assert!(e.lean_open());
    e.on_key_requested("s");
    tokio::time::sleep(std::time::Duration::from_millis(1_500)).await;
    eprintln!("[battery] key_requested while backgrounded: pending-lists={}", count(&log, "key-requests/pending"));
    assert_eq!(count(&log, "key-requests/pending"), 0, "backgrounded: no request at all (the jitter alone is up to 1.2 s)");
    assert!(e.bg_sweeps_skipped.load(Relaxed), "remembered for the next foreground");
    e.in_background.store(false, Relaxed);
    e.on_key_requested("s");
    for _ in 0..40 { if count(&log, "key-requests/pending") > 0 { break; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
    assert_eq!(count(&log, "key-requests/pending"), 1, "foreground: served as before");
}
