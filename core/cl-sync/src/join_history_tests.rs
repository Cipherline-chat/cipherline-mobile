//! Owner bug (2026-11-28, iPhone): "When I joined a server the first channel I opened doesn't have any of the past messages in it and
//! they don't load." End to end through the real core: join -> open the first channel the way the phones do (pane open, key pull,
//! history page) -> a holder answers the key request -> the history must be readable on that open channel without re-opening it.
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use cl_crypto::envelope::{self, RecipientDevice, SenderIdentity};
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::key_pacing::tests::{engine_on, serve};

const SV: &str = "11111111-0000-0000-0000-00000000000s";
const CH: &str = "22222222-0000-0000-0000-0000000000c1";

fn holder() -> &'static ed25519_dalek::SigningKey {
    static K: std::sync::OnceLock<ed25519_dalek::SigningKey> = std::sync::OnceLock::new();
    K.get_or_init(cl_crypto::keys::generate_ed25519)
}
fn holder_pub() -> String { cl_crypto::encoding::b64(holder().verifying_key().as_bytes()) }
fn key_of(epoch: u32) -> [u8; 32] { [epoch as u8 + 40; 32] }

/// A `channel_key` envelope for CH#epoch from the holder (peer / peer-dev) to `e`'s device (dev-1).
fn key_envelope(e: &Engine, epoch: u32) -> String {
    let spk = e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().into_iter().next().unwrap());
    let me = RecipientDevice { device_id: "dev-1".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: None };
    let pubk = holder_pub();
    let sender = SenderIdentity { signing_key: holder(), identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    let content = json!({ "type": "channel_key", "channel_id": CH, "epoch": epoch, "key_b64": cl_crypto::encoding::b64(&key_of(epoch)) });
    envelope::encrypt_for_devices(&content.to_string(), &sender, &[me], None).unwrap().envelope_b64
}

/// A history row from the holder under `epoch`.
fn row(i: usize, epoch: u32) -> Value {
    use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
    let w = encrypt_channel_message(&key_of(epoch), CH, epoch, &format!(r#"{{"type":"text","text":"past {i}"}}"#), ChannelSender { user_id: Some("peer"), device_id: Some("peer-dev") }, holder()).unwrap();
    json!({ "id": format!("33333333-0000-0000-0000-{i:012}"), "kind": "message", "sender_user_id": "peer", "sender_device_id": "peer-dev", "deleted": false,
            "sender_identity_pub_b64": holder_pub(), "epoch": w.epoch, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64,
            "signature_b64": w.signature_b64, "created_at": format!("2026-11-20T10:{:02}:{:02}.000Z", i / 60, i % 60) })
}

struct World {
    e: Arc<Engine>,
    log: Arc<Mutex<Vec<String>>>,
    /// The holder has answered: its envelopes are waiting on the server.
    answered: Arc<AtomicBool>,
    /// Key requests the server accepted from the phone.
    asks: Arc<AtomicUsize>,
}

/// The API as the joiner sees it: one text channel, latest epoch 2, 12 rows of history (epochs 1 and 2), the holder online.
/// `auto_answer`: the holder answers the first key request by itself (the server then pushes `channel_key_envelopes_ready`, which
/// the test delivers); otherwise the test decides when.
async fn world(history: Vec<Value>) -> World { world_with(history, 0).await }

/// `slow_first_lookup_ms`: the FIRST member-device lookup (the history page's sender check) takes this long.
async fn world_with(history: Vec<Value>, slow_first_lookup_ms: u64) -> World {
    let first_lookup = Arc::new(AtomicBool::new(true));
    let log = Arc::new(Mutex::new(vec![]));
    let answered = Arc::new(AtomicBool::new(false));
    let asks = Arc::new(AtomicUsize::new(0));
    let pending: Arc<Mutex<String>> = Arc::new(Mutex::new("[]".into()));
    let acked: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
    let (ans, pend, ak, asks2, fl) = (answered.clone(), pending.clone(), acked.clone(), asks.clone(), first_lookup.clone());
    let rows = Arc::new(history);
    let perms = ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string();
    let port = serve(log.clone(), move |m, p, _| {
        let p = p.trim_start_matches("/v1");
        match (m, p) {
            ("POST", x) if x.starts_with("/invites/") => (200, json!({ "server_id": SV }).to_string()),
            ("GET", "/servers") => (200, json!([{ "server_id": SV, "name": "Joined" }]).to_string()),
            ("GET", x) if x == format!("/servers/{SV}/channels") => (200, json!([{ "channel_id": CH, "server_id": SV, "kind": "text", "name": "general", "position": 0, "latest_epoch": 2, "my_permissions": perms, "view_scope": "all" }]).to_string()),
            ("GET", x) if x.contains("channel-keys/pending") => {
                if !ans.load(Ordering::SeqCst) { return (200, "[]".into()); }
                let acked = ak.lock().unwrap().clone();
                let list: Vec<Value> = serde_json::from_str::<Vec<Value>>(&pend.lock().unwrap()).unwrap().into_iter().filter(|v| !acked.contains(&v["envelope_id"].as_str().unwrap().to_owned())).collect();
                (200, Value::Array(list).to_string())
            }
            ("POST", x) if x.contains("channel-keys/ack") => (200, "{}".into()),
            ("POST", x) if x.ends_with("/key-requests") || x.ends_with("/key-request") => { asks2.fetch_add(1, Ordering::SeqCst); (200, json!({ "latest_epoch": 2, "results": [{ "channel_id": CH, "latest_epoch": 2 }] }).to_string()) }
            ("GET", x) if x.contains("/members/peer/devices") => {
                if fl.swap(false, Ordering::SeqCst) && slow_first_lookup_ms > 0 { std::thread::sleep(std::time::Duration::from_millis(slow_first_lookup_ms)); }
                (200, json!([{ "device_id": "peer-dev", "identity_pub_b64": holder_pub() }]).to_string())
            }
            ("GET", x) if x.contains("/viewers") => (200, r#"{"all":true}"#.into()),
            ("GET", x) if x.ends_with("/epoch") => (200, r#"{"epoch":2}"#.into()),
            ("GET", x) if x.contains("/key-epochs") => (200, json!([{ "channel_id": CH, "epochs": [{ "epoch": 1 }, { "epoch": 2 }] }]).to_string()),
            ("GET", x) if x.starts_with(&format!("/channels/{CH}/messages")) => {
                let all = rows.as_ref().clone();
                match x.split("ids=").nth(1).map(|r| r.split('&').next().unwrap_or("").to_owned()) {
                    Some(want) => (200, Value::Array(all.into_iter().filter(|r| want.contains(r["id"].as_str().unwrap())).collect()).to_string()),
                    None => (200, Value::Array(all).to_string()),
                }
            }
            ("GET", x) if x.contains("/categories") || x.contains("/unread") || x.contains("/dividers") || x.contains("key-requests/pending") || x.contains("pinned-epochs") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }
    }).await;
    let e = engine_on(port);
    e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "user-a").unwrap());
    // The holder's envelopes, built now (they need the joiner's signed prekey) and released when it answers.
    *pending.lock().unwrap() = json!([
        { "envelope_id": "env-2", "channel_id": CH, "epoch": 2, "ciphertext_b64": key_envelope(&e, 2) },
        { "envelope_id": "env-1", "channel_id": CH, "epoch": 1, "ciphertext_b64": key_envelope(&e, 1) },
    ]).to_string();
    let _ = acked;
    World { e, log, answered, asks }
}

fn history() -> Vec<Value> { (0..12).map(|i| row(i, if i < 6 { 1 } else { 2 })).collect() }

fn thread(e: &Engine) -> (usize, usize) {
    let rows = e.with_store(|s| repo::messages_before(s.conn(), CH, None, 100)).unwrap();
    (rows.iter().filter(|m| !m.placeholder).count(), rows.iter().filter(|m| m.placeholder).count())
}

async fn wait_for(mut f: impl FnMut() -> bool, ms: u64) -> bool {
    for _ in 0..(ms / 50) { if f() { return true; } tokio::time::sleep(std::time::Duration::from_millis(50)).await; }
    f()
}

/// What the phones do when a channel is opened (iOS ThreadView `.task` / Android ThreadScreen): pane open, the key pull (waited on at most
/// 2 s), then the newest history page.
async fn open_channel(e: &Arc<Engine>) {
    e.key_wait_pane_open(CH);
    let pull = { let e = e.clone(); tokio::spawn(async move { let _ = e.pull_channel_keys(SV).await; }) };
    let _ = tokio::time::timeout(std::time::Duration::from_secs(2), pull).await;
    let _ = e.sync_channel(SV, CH, None).await;
}

/// The holder answers while the channel is open: the server pushes `channel_key_envelopes_ready`.
#[tokio::test(flavor = "multi_thread")]
async fn joiner_first_channel_history_unlocks_on_the_open_channel_when_the_holder_answers() {
    let w = world(history()).await;
    w.e.join_server("JOINCODE").await.unwrap();
    let _ = w.e.refresh_server_layout(SV).await; // the channel list the joiner lands on
    open_channel(&w.e).await;
    assert_eq!(thread(&w.e), (0, 12), "no key yet: twelve rows waiting on the key, none lost");
    assert!(wait_for(|| w.asks.load(Ordering::SeqCst) > 0, 3000).await, "the joiner asked for the channel's keys: {:?}", w.log.lock().unwrap());
    w.answered.store(true, Ordering::SeqCst);
    w.e.on_server_event("server:channel_key_envelopes_ready", &json!({ "server_id": SV }));
    assert!(wait_for(|| thread(&w.e) == (12, 0), 5000).await, "the history unlocks on the open channel: {:?} {:?}", thread(&w.e), w.log.lock().unwrap());
}

/// The holder answered but the push was missed (socket reconnecting right after the join): the re-ask schedule's pull must find it.
#[tokio::test(flavor = "multi_thread")]
async fn joiner_first_channel_history_unlocks_without_the_push() {
    let w = world(history()).await;
    w.e.join_server("JOINCODE").await.unwrap();
    let _ = w.e.refresh_server_layout(SV).await; // the channel list the joiner lands on
    open_channel(&w.e).await;
    assert!(wait_for(|| w.asks.load(Ordering::SeqCst) > 0, 3000).await);
    w.answered.store(true, Ordering::SeqCst);
    assert!(wait_for(|| thread(&w.e) == (12, 0), 15000).await, "the history unlocks without the push: {:?} {:?}", thread(&w.e), w.log.lock().unwrap());
}

/// The holder answered BEFORE the channel was opened (the join's own ask was served in a second): keys already installed, the first page
/// decrypts at once.
#[tokio::test(flavor = "multi_thread")]
async fn joiner_with_keys_already_in_reads_history_on_first_open() {
    let w = world(history()).await;
    w.answered.store(true, Ordering::SeqCst);
    w.e.join_server("JOINCODE").await.unwrap();
    let _ = w.e.refresh_server_layout(SV).await; // the channel list the joiner lands on
    assert!(wait_for(|| w.e.held_epochs(CH).len() == 2, 5000).await, "the join's prefetch pulled both epochs");
    open_channel(&w.e).await;
    assert_eq!(thread(&w.e), (12, 0));
}

/// The keys land WHILE the first history page is being ingested (its sender check is a network round trip): the heal the install
/// starts finds nothing stored yet, and the phones' re-sync on `ChannelKeysChanged` can finish before the stale ingest does. Every row
/// must still end up readable, once, on the open channel.
#[tokio::test(flavor = "multi_thread")]
async fn joiner_keys_landing_mid_ingest_still_unlock_every_row() {
    let w = world_with(history(), 1200).await;
    w.e.join_server("JOINCODE").await.unwrap();
    let _ = w.e.refresh_server_layout(SV).await;
    // join_server's own prefetch pulled (nothing yet) and its sender lookups are spent elsewhere: make the PAGE's lookup the slow one.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    w.e.key_wait_pane_open(CH);
    let e1 = w.e.clone();
    let first = tokio::spawn(async move { e1.sync_channel(SV, CH, None).await });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await; // the page is in its sender check now
    // The holder answers; the pull installs both epochs (and starts its heal); the phone re-syncs the open channel on ChannelKeysChanged.
    w.answered.store(true, Ordering::SeqCst);
    let out = w.e.pull_channel_keys(SV).await.unwrap();
    assert_eq!(out.installed, 2, "{out:?}");
    let _ = w.e.sync_channel(SV, CH, None).await;
    eprintln!("[race] after re-sync: {:?}", thread(&w.e));
    let _ = first.await;
    eprintln!("[race] after the first page: {:?} log={:?}", thread(&w.e), w.log.lock().unwrap());
    assert!(wait_for(|| thread(&w.e) == (12, 0), 8000).await, "every row readable exactly once: {:?}", thread(&w.e));
}

// ── a big server: thirty channels, the one opened installs last ─────────────────────────────────────

/// The API's `channelViewers` window (10 s) at the core's test time scale (cool-downs and follow-ups run 100x faster in tests).
const VIEWERS_WINDOW_MS: u64 = 100;

fn ch(i: usize) -> String { format!("22222222-0000-0000-0000-0000000000{i:02}") }

fn key_envelope_for(e: &Engine, channel: &str, epoch: u32) -> String {
    let spk = e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().into_iter().next().unwrap());
    let me = RecipientDevice { device_id: "dev-1".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: None };
    let pubk = holder_pub();
    let sender = SenderIdentity { signing_key: holder(), identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    let content = json!({ "type": "channel_key", "channel_id": channel, "epoch": epoch, "key_b64": cl_crypto::encoding::b64(&key_of(epoch)) });
    envelope::encrypt_for_devices(&content.to_string(), &sender, &[me], None).unwrap().envelope_b64
}

fn row_in(channel: &str, i: usize, epoch: u32) -> Value {
    use cl_crypto::channel::{binding::ChannelSender, encrypt_channel_message};
    let w = encrypt_channel_message(&key_of(epoch), channel, epoch, &format!(r#"{{"type":"text","text":"past {i}"}}"#), ChannelSender { user_id: Some("peer"), device_id: Some("peer-dev") }, holder()).unwrap();
    json!({ "id": format!("44444444-0000-0000-0000-{i:012}"), "kind": "message", "sender_user_id": "peer", "sender_device_id": "peer-dev", "deleted": false,
            "sender_identity_pub_b64": holder_pub(), "epoch": w.epoch, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64,
            "signature_b64": w.signature_b64, "created_at": format!("2026-11-20T11:00:{:02}.000Z", i) })
}

/// Thirty channels the joiner may view; the API's `channelViewers` bucket (20 per 10 s) refuses the rest of a burst. `scope`: what the
/// channel list says (`all` / `restricted`). Returns (engine, log, the open channel, answered flag).
async fn big_world(scope: &'static str) -> (Arc<Engine>, Arc<Mutex<Vec<String>>>, String, Arc<AtomicBool>) { big_world_w(scope, VIEWERS_WINDOW_MS).await }

async fn big_world_w(scope: &'static str, window_ms: u64) -> (Arc<Engine>, Arc<Mutex<Vec<String>>>, String, Arc<AtomicBool>) {
    const N: usize = 30;
    let log = Arc::new(Mutex::new(vec![]));
    let answered = Arc::new(AtomicBool::new(false));
    let pending: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![]));
    let acked: Arc<Mutex<std::collections::HashSet<String>>> = Arc::new(Mutex::new(Default::default()));
    let viewer_calls: Arc<Mutex<Vec<std::time::Instant>>> = Arc::new(Mutex::new(vec![]));
    let open = ch(N - 1);
    let rows: Arc<Vec<Value>> = Arc::new((0..10).map(|i| row_in(&open, i, if i < 5 { 1 } else { 2 })).collect());
    let perms = ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string();
    let list: Vec<Value> = (0..N).map(|i| json!({ "channel_id": ch(i), "server_id": SV, "kind": "text", "name": format!("c{i}"), "position": i, "latest_epoch": 2, "my_permissions": perms, "view_scope": scope })).collect();
    let (ans, pend, ak, vc, open2) = (answered.clone(), pending.clone(), acked.clone(), viewer_calls.clone(), open.clone());
    let port = serve(log.clone(), move |m, p, _| {
        let p = p.trim_start_matches("/v1");
        match (m, p) {
            ("POST", x) if x.starts_with("/invites/") => (200, json!({ "server_id": SV }).to_string()),
            ("GET", "/servers") => (200, json!([{ "server_id": SV, "name": "Big" }]).to_string()),
            ("GET", x) if x == format!("/servers/{SV}/channels") => (200, Value::Array(list.clone()).to_string()),
            ("GET", x) if x.contains("channel-keys/pending") => {
                if !ans.load(Ordering::SeqCst) { return (200, "[]".into()); }
                let a = ak.lock().unwrap().clone();
                (200, Value::Array(pend.lock().unwrap().iter().filter(|v| !a.contains(v["envelope_id"].as_str().unwrap())).cloned().collect()).to_string())
            }
            ("POST", x) if x.contains("channel-keys/ack") => (200, "{}".into()),
            ("POST", x) if x.ends_with("/key-requests") || x.ends_with("/key-request") => (200, json!({ "latest_epoch": 2 }).to_string()),
            ("GET", x) if x.contains("/members/peer/devices") => (200, json!([{ "device_id": "peer-dev", "identity_pub_b64": holder_pub() }]).to_string()),
            ("GET", x) if x.contains("/viewers") => {
                let mut v = vc.lock().unwrap();
                let now = std::time::Instant::now();
                v.retain(|t| now.duration_since(*t) < std::time::Duration::from_millis(window_ms));
                if v.len() >= 20 { return (429, r#"{"message":"ThrottlerException: Too Many Requests"}"#.into()); }
                v.push(now);
                (200, r#"{"all":true}"#.into())
            }
            ("GET", x) if x.ends_with("/epoch") => (200, r#"{"epoch":2}"#.into()),
            ("GET", x) if x.starts_with(&format!("/channels/{open2}/messages")) => {
                let all = rows.as_ref().clone();
                match x.split("ids=").nth(1).map(|r| r.split('&').next().unwrap_or("").to_owned()) {
                    Some(want) => (200, Value::Array(all.into_iter().filter(|r| want.contains(r["id"].as_str().unwrap())).collect()).to_string()),
                    None => (200, Value::Array(all).to_string()),
                }
            }
            ("GET", x) if x.contains("/messages") || x.contains("/categories") || x.contains("/unread") || x.contains("/dividers") || x.contains("key-requests/pending") || x.contains("pinned-epochs") || x.contains("key-epochs") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }
    }).await;
    let e = engine_on(port);
    e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "user-a").unwrap());
    let mut envs = vec![];
    for i in 0..N { for ep in [2u32, 1] { envs.push(json!({ "envelope_id": format!("env-{i}-{ep}"), "channel_id": ch(i), "epoch": ep, "ciphertext_b64": key_envelope_for(&e, &ch(i), ep) })); } }
    *pending.lock().unwrap() = envs;
    (e, log, open, answered)
}

fn open_thread(e: &Engine, c: &str) -> (usize, usize) {
    let rows = e.with_store(|s| repo::messages_before(s.conn(), c, None, 100)).unwrap();
    (rows.iter().filter(|m| !m.placeholder).count(), rows.iter().filter(|m| m.placeholder).count())
}

async fn big_join_open_and_time(scope: &'static str, read_layout: bool) -> Option<u128> {
    let (e, log, open, answered) = big_world(scope).await;
    e.join_server("JOINCODE").await.unwrap();
    if read_layout { let _ = e.refresh_server_layout(SV).await; }
    e.key_wait_pane_open(&open);
    let _ = e.sync_channel(SV, &open, None).await;
    let t0 = std::time::Instant::now();
    answered.store(true, Ordering::SeqCst);
    e.on_server_event("server:channel_key_envelopes_ready", &json!({ "server_id": SV }));
    let ok = wait_for(|| open_thread(&e, &open) == (10, 0), 45_000).await;
    let viewers = log.lock().unwrap().iter().filter(|l| l.contains("/viewers")).count();
    eprintln!("[big] scope={scope} layout_read={read_layout}: open channel unlocked={ok} after {} ms; viewers GETs={viewers}; open={:?}", t0.elapsed().as_millis(), open_thread(&e, &open));
    ok.then(|| t0.elapsed().as_millis())
}

#[tokio::test(flavor = "multi_thread")]
async fn big_server_joiner_open_channel_unlocks_promptly_layout_read_all_scope() {
    assert!(big_join_open_and_time("all", true).await.is_some_and(|ms| ms < 5_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn big_server_joiner_open_channel_unlocks_promptly_restricted_scope() {
    assert!(big_join_open_and_time("restricted", true).await.is_some_and(|ms| ms < 5_000));
}

#[tokio::test(flavor = "multi_thread")]
async fn big_server_joiner_open_channel_unlocks_promptly_before_the_layout_is_cached() {
    assert!(big_join_open_and_time("all", false).await.is_some_and(|ms| ms < 5_000));
}

// ── install order ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn install_order_puts_the_open_channel_first_then_every_newest_then_history() {
    let mut envs: Vec<(String, i64)> = vec![("a".into(), 1), ("a".into(), 3), ("open".into(), 1), ("b".into(), 2), ("open".into(), 2), ("b".into(), 1)];
    let mut newest = std::collections::HashMap::new();
    for (c, e) in &envs { let n = newest.entry(c.clone()).or_insert(*e); *n = (*n).max(*e); }
    envs.sort_by(|x, y| crate::channels::install_order((&x.0, x.1), (&y.0, y.1), &newest, Some("open")));
    let got: Vec<String> = envs.iter().map(|(c, e)| format!("{c}#{e}")).collect();
    assert_eq!(got, ["open#2", "open#1", "a#3", "b#2", "a#1", "b#1"], "ties keep the server's order (a stable sort)");
    // Nothing open: desktop's order exactly (newest of each channel first, then history newest-first).
    envs.sort_by(|x, y| crate::channels::install_order((&x.0, x.1), (&y.0, y.1), &newest, None));
    let got: Vec<String> = envs.iter().map(|(c, e)| format!("{c}#{e}")).collect();
    assert_eq!(got, ["a#3", "open#2", "b#2", "open#1", "a#1", "b#1"]);
}

/// The open channel of a big server is not the one left waiting when a pull stops part-way: restricted channels cost a `/viewers` lookup
/// each, the API's bucket refuses the 21st, and the rest waits for the cool-down. The opened channel is installed (and healed) first.
#[tokio::test(flavor = "multi_thread")]
async fn big_server_the_open_channel_is_installed_before_the_viewers_bucket_runs_out() {
    // The real 10 s window: one pull meets the bucket's limit.
    let (e, log, open, answered) = big_world_w("restricted", 10_000).await;
    e.join_server("JOINCODE").await.unwrap();
    let _ = e.refresh_server_layout(SV).await;
    e.key_wait_pane_open(&open);
    let _ = e.sync_channel(SV, &open, None).await;
    answered.store(true, Ordering::SeqCst);
    let out = e.pull_channel_keys(SV).await.unwrap();
    assert_eq!(open_thread(&e, &open).0 + open_thread(&e, &open).1, 10);
    assert_eq!(e.held_epochs(&open).len(), 2, "the open channel's two epochs went first: {out:?}");
    assert!(out.deferred > 0, "the bucket did run out for the rest (else this test proves nothing): {out:?}");
    assert!(wait_for(|| open_thread(&e, &open) == (10, 0), 3_000).await, "{:?}", open_thread(&e, &open));
    let _ = log;
}

// ── holder side: routing and member_join (desktop keyServePass) ───────────────────────────────────────

/// A holder of CH (epochs 1, 2) whose server answers `pending` / `summary` from closures.
async fn holder_world(route: impl Fn(&str, &str) -> Option<(u16, String)> + Send + Sync + 'static) -> (Arc<Engine>, Arc<Mutex<Vec<String>>>) {
    let log = Arc::new(Mutex::new(vec![]));
    let joiner_dev = crate::key_owed::tests::bundle("joiner-dev");
    let perms = ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string();
    let port = serve(log.clone(), move |m, p, _| {
        let p = p.trim_start_matches("/v1");
        if let Some(r) = route(m, p) { return r; }
        match (m, p) {
            ("GET", x) if x.contains("/members/joiner/devices") => (200, json!([joiner_dev.clone()]).to_string()),
            ("GET", x) if x == format!("/servers/{SV}/channels") => (200, json!([{ "channel_id": CH, "server_id": SV, "kind": "text", "name": "general", "latest_epoch": 2, "my_permissions": perms, "view_scope": "all" }]).to_string()),
            ("GET", x) if x.contains("/viewers") => (200, r#"{"all":true}"#.into()),
            ("GET", x) if x.contains("pinned-epochs") || x.contains("key-epochs") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }
    }).await;
    let e = engine_on(port);
    e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::USER_ID, "user-a").unwrap());
    e.cache_put_pub(&format!("server_layout_v1:{SV}"), &crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
        channel_id: CH.into(), server_id: SV.into(), kind: "text".into(), name: "general".into(), my_permissions: "196608".into(), latest_epoch: 2, view_scope: "all".into(), ..Default::default() }], ..Default::default() }).unwrap();
    for ep in [1u32, 2] {
        e.update_keyring(CH, |kr| kr.set(CH, ep as i64, &cl_crypto::encoding::b64(&key_of(ep)), &cl_crypto::time::to_iso(cl_net::api::now_ms() + 86_400_000), None).unwrap()).unwrap();
    }
    (e, log)
}

fn count(log: &Arc<Mutex<Vec<String>>>, pat: &str) -> usize { log.lock().unwrap().iter().filter(|l| l.contains(pat)).count() }

/// The serve pass lists only the requests routed to this member (or escalated), like desktop's (`routed: 1`).
#[tokio::test(flavor = "multi_thread")]
async fn the_serve_pass_lists_only_requests_routed_to_this_member() {
    let (e, log) = holder_world(|_, _| None).await;
    e.serve_key_requests(SV).await.unwrap();
    let lists: Vec<String> = log.lock().unwrap().iter().filter(|l| l.contains("key-requests/pending")).cloned().collect();
    assert!(!lists.is_empty());
    assert!(lists.iter().all(|l| l.contains("epochs=1") && l.contains("routed=1")), "{lists:?}");
}

#[test]
fn the_hand_off_listing_is_read_like_desktop_join_check_rows() {
    use crate::key_serve::{joiner_asked, JoinerAsked};
    assert_eq!(joiner_asked(&json!({ "asked": true, "serve_now": true }), "j"), JoinerAsked::Asked { serve_now: Some(true) });
    assert_eq!(joiner_asked(&json!({ "asked": true, "serve_now": false }), "j"), JoinerAsked::Asked { serve_now: Some(false) });
    assert_eq!(joiner_asked(&json!({ "asked": false, "serve_now": false }), "j"), JoinerAsked::Nothing);
    assert_eq!(joiner_asked(&json!({}), "j"), JoinerAsked::Nothing);
    // An API without `summary` lists rows: only the joiner's count.
    assert_eq!(joiner_asked(&json!([{ "requester_user_id": "other" }]), "j"), JoinerAsked::Nothing);
    assert_eq!(joiner_asked(&json!([{ "requester_user_id": "j" }]), "j"), JoinerAsked::Asked { serve_now: None });
    assert_eq!(joiner_asked(&json!([{ "requester_user_id": "j", "serve_now": false }, { "requester_user_id": "j", "serve_now": false }]), "j"), JoinerAsked::Asked { serve_now: Some(false) });
    assert_eq!(joiner_asked(&json!([{ "requester_user_id": "j", "serve_now": false }, { "requester_user_id": "j", "serve_now": true }]), "j"), JoinerAsked::Asked { serve_now: Some(true) });
}

/// A joiner that asked: answered through the serve pass (the routed listing), never a push of every epoch.
#[tokio::test(flavor = "multi_thread")]
async fn member_join_hands_off_to_the_joiners_own_requests() {
    let (e, log) = holder_world(|m, p| (m == "GET" && p.contains("summary=1")).then(|| (200, r#"{"asked":true,"serve_now":true}"#.to_string()))).await;
    let out = e.serve_keys_to(SV, "joiner").await.unwrap();
    assert_eq!(out, crate::key_serve::MemberJoinOutcome::Handoff);
    let lists: Vec<String> = log.lock().unwrap().iter().filter(|l| l.contains("key-requests/pending")).cloned().collect();
    assert!(lists[0].contains("all=1") && lists[0].contains("requester=joiner") && lists[0].contains("summary=1") && lists[0].contains("epochs=1"), "{lists:?}");
    assert!(lists.iter().any(|l| l.contains("routed=1")), "the serve pass ran: {lists:?}");
    assert_eq!(count(&log, "key-handshake"), 0, "nothing pushed on the join itself (the pass found no routed request in this fake)");
    assert_eq!(count(&log, "/members/joiner/devices"), 0);
}

/// Routed to another holder (which the API pushed): no pass at all.
#[tokio::test(flavor = "multi_thread")]
async fn member_join_runs_no_pass_when_nothing_is_ours_to_answer() {
    let (e, log) = holder_world(|m, p| (m == "GET" && p.contains("summary=1")).then(|| (200, r#"{"asked":true,"serve_now":false}"#.to_string()))).await;
    assert_eq!(e.serve_keys_to(SV, "joiner").await.unwrap(), crate::key_serve::MemberJoinOutcome::Handoff);
    assert_eq!(count(&log, "routed=1"), 0, "no serve pass");
    assert_eq!(count(&log, "key-handshake"), 0);
}

/// A joiner that never asks (four looks over ~35 s, compressed here): the one-shot distribution, every held epoch, to its device.
#[tokio::test(flavor = "multi_thread")]
async fn member_join_distributes_only_when_the_joiner_never_asks() {
    let (e, log) = holder_world(|m, p| (m == "GET" && p.contains("summary=1")).then(|| (200, r#"{"asked":false,"serve_now":false}"#.to_string()))).await;
    assert_eq!(e.serve_keys_to(SV, "joiner").await.unwrap(), crate::key_serve::MemberJoinOutcome::Distributed);
    assert_eq!(count(&log, "summary=1"), 4, "the first look plus desktop's three re-checks");
    assert!(count(&log, "key-handshake") >= 1, "{:?}", log.lock().unwrap());
}

/// No listing ever answered: nothing pushed blind.
#[tokio::test(flavor = "multi_thread")]
async fn member_join_pushes_nothing_when_the_api_never_answers() {
    let (e, log) = holder_world(|m, p| (m == "GET" && p.contains("summary=1")).then(|| (503, "{}".to_string()))).await;
    assert_eq!(e.serve_keys_to(SV, "joiner").await.unwrap(), crate::key_serve::MemberJoinOutcome::Unknown);
    assert_eq!(count(&log, "key-handshake"), 0);
    assert_eq!(count(&log, "/members/joiner/devices"), 0);
}

/// A device holding no key of the server's keyed channels makes no request at all.
#[tokio::test(flavor = "multi_thread")]
async fn member_join_on_a_keyless_device_asks_nothing() {
    let (e, log) = holder_world(|_, _| None).await;
    for ep in [1, 2] { let _ = e.update_keyring(CH, |kr| kr.discard(CH, ep)); }
    assert!(e.held_epochs(CH).is_empty());
    let before = log.lock().unwrap().len();
    assert_eq!(e.serve_keys_to(SV, "joiner").await.unwrap(), crate::key_serve::MemberJoinOutcome::NothingHeld);
    assert_eq!(log.lock().unwrap().len(), before, "no request");
}
