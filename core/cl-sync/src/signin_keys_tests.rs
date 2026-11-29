//! Owner bug (Android 3309, 2026-11-29): signed into an existing account on a fresh install, opened a LARGE server: "server latest #N,
//! held none, asked 14-92 s ago" for most of ~70 channels, a few "server latest #66, held #10".
//!
//! Prod (read-only, the owner's new device): every key request of the 42-channel server was answered by the holders within 1-8 s
//! (~1 000 envelopes, every epoch of 30 channels). The phone acknowledged ~20 of them per pull — one channel-viewers lookup per channel,
//! the API's `channelViewers` bucket is 20 per 10 s — then stopped the whole pull on the 21st; the next pull re-asked the same channels'
//! viewers and got one more epoch each; the follow-up chain spent its four steps inside the shared cool-down and the backlog waited for
//! the 5-minute tick (03:04:07 -> 03:09:46, nothing acknowledged). And thirteen channels were asked only for the epoch their newest
//! rows were sealed under (#10), never for the newest (#66).
//!
//! These tests drive the real pull / follow-up chain / ask code against an in-process API with that bucket.
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cl_crypto::envelope::{self, RecipientDevice, SenderIdentity};
use cl_store::repo;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::engine::Engine;
use crate::key_pacing::tests::engine_on;

const SV: &str = "11111111-0000-0000-0000-0000000000a1";

fn holder() -> &'static ed25519_dalek::SigningKey {
    static K: std::sync::OnceLock<ed25519_dalek::SigningKey> = std::sync::OnceLock::new();
    K.get_or_init(cl_crypto::keys::generate_ed25519)
}
fn holder_pub() -> String { cl_crypto::encoding::b64(holder().verifying_key().as_bytes()) }
fn key_of(epoch: u32) -> [u8; 32] { [epoch as u8 + 40; 32] }
fn ch(i: usize) -> String { format!("22222222-0000-0000-0000-0000000001{i:02}") }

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
    json!({ "id": format!("55555555-0000-0000-0000-{i:012}"), "kind": "message", "sender_user_id": "peer", "sender_device_id": "peer-dev", "deleted": false,
            "sender_identity_pub_b64": holder_pub(), "epoch": w.epoch, "nonce_b64": w.nonce_b64, "ciphertext_b64": w.ciphertext_b64,
            "signature_b64": w.signature_b64, "created_at": format!("2026-11-20T11:00:{:02}.000Z", i) })
}

type Route = dyn Fn(&str, &str, &str) -> (u16, String) + Send + Sync;

/// A tiny HTTP server that hands the route the request BODY too, and logs "METHOD path body".
async fn serve(log: Arc<Mutex<Vec<String>>>, route: Arc<Route>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let (log, route) = (log.clone(), route.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let head_end = loop {
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
                    let mut tmp = [0u8; 16384];
                    match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                };
                let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                let len = head.lines().filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok()).unwrap_or(0);
                while buf.len() < head_end + len {
                    let mut tmp = [0u8; 16384];
                    match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                }
                let body = String::from_utf8_lossy(&buf[head_end..head_end + len]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                log.lock().unwrap().push(format!("{m} {p} {body}"));
                let (code, out) = route(&m, p.trim_start_matches("/v1"), &body);
                // A throttled answer carries a Retry-After (whole seconds) SHORTER than the bucket's window, honoured unscaled by the core:
                // the transport waits it out once and is refused again, then the shared cool-down holds the passes for it. That is
                // prod's shape (the API names the header `Retry-After-channelViewers`, so the transport waits its default 1 s, is refused
                // again inside the 10 s window, and the cool-down holds 11-16.5 s), kept in proportion under the tests' 100x compression.
                let ra = if code == 429 { "Retry-After: 2\r\n" } else { "" };
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\n{ra}Content-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes()).await;
            });
        }
    });
    port
}

/// The API's `channelViewers` window, scaled with the `Retry-After: 2` its 429 carries here (prod: 10 s, a 1 s blind retry, 11-16.5 s
/// cool-down). A real pull makes its twenty lookups well inside the window; so does a test pull inside 3 s.
const VIEWERS_WINDOW_MS: u64 = 3_000;
const N: usize = 30;
const EPOCHS: u32 = 12;

type Gate = Arc<Mutex<Option<Box<dyn Fn() -> bool + Send + Sync>>>>;
struct Big { e: Arc<Engine>, log: Arc<Mutex<Vec<String>>>, answered: Arc<AtomicBool>, acked: Arc<Mutex<HashSet<String>>>, list_gate: Gate }

/// A server with `N` channels the phone may view, none open to every member (each costs a viewers lookup), `EPOCHS` epochs each; the
/// holder has answered with every epoch of every channel (what prod shows for a keyless sign-in's "everything" asks).
async fn big_server(window_ms: u64) -> Big {
    let log = Arc::new(Mutex::new(vec![]));
    let answered = Arc::new(AtomicBool::new(false));
    let pending: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![]));
    let acked: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(Default::default()));
    let viewer_calls: Arc<Mutex<Vec<std::time::Instant>>> = Arc::new(Mutex::new(vec![]));
    let list_gate: Gate = Arc::new(Mutex::new(None));
    let lg = list_gate.clone();
    let perms = ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string();
    let list: Vec<Value> = (0..N).map(|i| json!({ "channel_id": ch(i), "server_id": SV, "kind": "text", "name": format!("c{i}"), "position": i, "latest_epoch": EPOCHS, "my_permissions": perms, "view_scope": "restricted" })).collect();
    let (ans, pend, ak, vc) = (answered.clone(), pending.clone(), acked.clone(), viewer_calls.clone());
    let route: Arc<Route> = Arc::new(move |m: &str, p: &str, body: &str| {
        match (m, p) {
            ("GET", "/servers") => (200, json!([{ "server_id": SV, "name": "Big" }]).to_string()),
            ("GET", x) if x == format!("/servers/{SV}/channels") => (200, Value::Array(list.clone()).to_string()),
            ("GET", x) if x.contains("channel-keys/pending") => {
                if lg.lock().unwrap().as_ref().is_some_and(|g| g()) { return (429, r#"{"message":"ThrottlerException: Too Many Requests"}"#.into()); }
                if !ans.load(Ordering::SeqCst) { return (200, "[]".into()); }
                let a = ak.lock().unwrap().clone();
                (200, Value::Array(pend.lock().unwrap().iter().filter(|v| !a.contains(v["envelope_id"].as_str().unwrap())).cloned().collect()).to_string())
            }
            ("POST", x) if x.contains("channel-keys/ack") => {
                let v: Value = serde_json::from_str(body).unwrap_or_default();
                let mut a = ak.lock().unwrap();
                for id in v["envelope_ids"].as_array().into_iter().flatten() { a.insert(id.as_str().unwrap_or("").to_owned()); }
                (200, "{}".into())
            }
            ("POST", x) if x.ends_with("/key-requests") || x.ends_with("/key-request") => (200, json!({ "latest_epoch": EPOCHS }).to_string()),
            ("GET", x) if x.contains("/members/peer/devices") => (200, json!([{ "device_id": "peer-dev", "identity_pub_b64": holder_pub() }]).to_string()),
            ("GET", x) if x.contains("/viewers") => {
                let mut v = vc.lock().unwrap();
                let now = std::time::Instant::now();
                v.retain(|t| now.duration_since(*t) < std::time::Duration::from_millis(window_ms));
                if v.len() >= 20 { return (429, r#"{"message":"ThrottlerException: Too Many Requests"}"#.into()); }
                v.push(now);
                (200, r#"{"all":false,"user_ids":["peer","user-a"]}"#.into())
            }
            ("GET", x) if x.ends_with("/epoch") => (200, json!({ "epoch": EPOCHS }).to_string()),
            ("GET", x) if x.contains("/messages") || x.contains("/categories") || x.contains("/unread") || x.contains("/dividers") || x.contains("key-requests/pending") || x.contains("pinned-epochs") || x.contains("key-epochs") => (200, "[]".into()),
            _ => (200, "{}".into()),
        }
    });
    let port = serve(log.clone(), route).await;
    let e = engine_on(port);
    let _ = e.refresh_server_layout(SV).await;
    let mut envs = vec![];
    for i in 0..N { for ep in (1..=EPOCHS).rev() { envs.push(json!({ "envelope_id": format!("env-{i}-{ep}"), "channel_id": ch(i), "epoch": ep, "ciphertext_b64": key_envelope_for(&e, &ch(i), ep) })); } }
    *pending.lock().unwrap() = envs;
    Big { e, log, answered, acked, list_gate }
}

fn held_total(e: &Engine) -> usize { (0..N).map(|i| e.held_epochs(&ch(i)).len()).sum() }
fn viewers_gets(log: &Arc<Mutex<Vec<String>>>) -> usize { log.lock().unwrap().iter().filter(|l| l.contains("/viewers")).count() }

async fn wait_for(mut f: impl FnMut() -> bool, ms: u64) -> bool {
    for _ in 0..(ms / 20) { if f() { return true; } tokio::time::sleep(std::time::Duration::from_millis(20)).await; }
    f()
}

/// Cause 1: a throttled lookup stopped the WHOLE pull, including envelopes whose checks this pull had already answered. The first pull
/// must install every epoch of every channel whose viewers it could read, not one epoch per channel.
#[tokio::test(flavor = "multi_thread")]
async fn a_throttled_lookup_leaves_only_the_envelopes_that_need_a_new_request() {
    // The real 10 s window: this pull meets the bucket and nothing refills it.
    let w = big_server(10_000).await;
    w.answered.store(true, Ordering::SeqCst);
    let out = w.e.pull_channel_keys(SV).await.unwrap();
    let views = viewers_gets(&w.log);
    eprintln!("[signin-keys] first pull: {out:?}, viewers GETs {views}, held {}", held_total(&w.e));
    assert!(out.deferred > 0, "the bucket did run out (else this proves nothing): {out:?}");
    // No request after the refusal: the channels behind the refused one were never asked about (the refused GET itself may be retried
    // once by the transport).
    let asked: HashSet<String> = w.log.lock().unwrap().iter().filter(|l| l.contains("/viewers")).map(|l| l.split("/channels/").nth(1).unwrap().split('/').next().unwrap().to_owned()).collect();
    assert!(asked.len() <= 21, "viewers asked for {} channels ({views} GETs)", asked.len());
    // Every channel whose viewers were answered (20) is complete: all EPOCHS of it, not just its newest.
    let complete = (0..N).filter(|i| w.e.held_epochs(&ch(*i)).len() == EPOCHS as usize).count();
    assert!(complete >= 19, "channels complete after one pull: {complete} (held {})", held_total(&w.e));
    assert_eq!(out.installed as usize, held_total(&w.e));
    // Nothing that was left behind was spent or acknowledged: it is all still on the server for the follow-up.
    assert_eq!(w.acked.lock().unwrap().len(), out.installed as usize);
}

/// Cause 2 + 3: the follow-up chain re-asked the same channels' viewers every pull (one more epoch each) and gave up after four
/// steps, three of them spent inside the shared cool-down. With answers kept across pulls and a chain that keeps going while it makes
/// progress, a fresh sign-in's backlog installs completely, without a person opening anything.
#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_sign_in_backlog_installs_completely_through_the_follow_up_chain() {
    let w = big_server(VIEWERS_WINDOW_MS).await;
    w.answered.store(true, Ordering::SeqCst);
    let t0 = std::time::Instant::now();
    w.e.on_server_event("server:channel_key_envelopes_ready", &json!({ "server_id": SV }));
    let ok = wait_for(|| held_total(&w.e) == N * EPOCHS as usize, 10_000).await;
    let views = viewers_gets(&w.log);
    eprintln!("[signin-keys] backlog: complete={ok} after {} ms; held {} of {}; viewers GETs {views}", t0.elapsed().as_millis(), held_total(&w.e), N * EPOCHS as usize);
    assert!(ok, "held {} of {}", held_total(&w.e), N * EPOCHS as usize);
    // One viewers read per channel (plus the one refused at the bucket's edge per throttled pull), not one per channel per pull.
    assert!(views <= N + 4, "viewers GETs {views}");
}

/// The pending listing itself refused (429 from the account's `default` bucket during a sign-in burst): the pass used to end there and
/// the envelopes waited for the next trigger. It is followed up like envelopes left behind.
#[tokio::test(flavor = "multi_thread")]
async fn a_throttled_pending_listing_is_followed_up() {
    let w = big_server(VIEWERS_WINDOW_MS).await;
    let refused = Arc::new(AtomicBool::new(true));
    // The listing answers 429 until the test lets it through; the holder has already answered.
    w.answered.store(true, Ordering::SeqCst);
    let r = refused.clone();
    *w.list_gate.lock().unwrap() = Some(Box::new(move || r.load(Ordering::SeqCst)));
    assert!(w.e.pull_channel_keys(SV).await.is_err());
    refused.store(false, Ordering::SeqCst);
    assert!(wait_for(|| held_total(&w.e) == N * EPOCHS as usize, 15_000).await, "held {} of {}", held_total(&w.e), N * EPOCHS as usize);
}

/// A kept answer only ever says yes: a list from an earlier pull that does not name the distributor is asked again before anything is
/// refused (a member who just got the role, a device added since).
#[tokio::test(flavor = "multi_thread")]
async fn a_kept_viewer_list_never_refuses_a_key_without_asking_again() {
    let w = big_server(10_000).await;
    // An earlier pull's answer for channel 0: the distributor was not a viewer then.
    { let p = w.e.pacing(); p.lock().unwrap().lookups.put_viewers(SV, &ch(0), &json!({ "all": false, "user_ids": ["user-a"] }), cl_net::api::now_ms()); }
    // ... and a fresh "yes" kept for channel 1.
    { let p = w.e.pacing(); p.lock().unwrap().lookups.put_viewers(SV, &ch(1), &json!({ "all": true }), cl_net::api::now_ms()); }
    w.answered.store(true, Ordering::SeqCst);
    let _ = w.e.pull_channel_keys(SV).await.unwrap();
    assert_eq!(w.e.held_epochs(&ch(0)).len(), EPOCHS as usize, "the stale 'no' was re-asked and the server said yes");
    assert_eq!(w.e.held_epochs(&ch(1)).len(), EPOCHS as usize);
    let log = w.log.lock().unwrap().clone();
    assert!(log.iter().any(|l| l.contains(&format!("/channels/{}/viewers", ch(0)))), "channel 0's viewers were asked again");
    assert!(!log.iter().any(|l| l.contains(&format!("/channels/{}/viewers", ch(1)))), "channel 1's kept yes was used");
}

#[test]
fn a_follow_up_round_that_settles_nothing_is_not_progress() {
    use crate::channels::{deferred_round_progressed, KeyPullOutcome};
    assert!(!deferred_round_progressed(&KeyPullOutcome { deferred: 5, ..Default::default() }));
    assert!(deferred_round_progressed(&KeyPullOutcome { installed: 1, acked: 1, deferred: 5, ..Default::default() }));
    assert!(deferred_round_progressed(&KeyPullOutcome { rejected: 1, acked: 1, deferred: 5, ..Default::default() }));
}

// ── cause 4: a row-driven ask names the channel's newest epoch too ──────────────────────────────────

/// One channel, latest epoch 66 on the server; its newest page holds rows sealed under #10 only (prod: "server latest #66, held #10").
#[tokio::test(flavor = "multi_thread")]
async fn a_page_of_old_rows_asks_for_the_channels_newest_epoch_too() {
    const C: &str = "22222222-0000-0000-0000-0000000002c1";
    let log = Arc::new(Mutex::new(vec![]));
    let rows: Vec<Value> = (0..5).map(|i| row_in(C, i, 10)).collect();
    let perms = ((1u64 << 16) | (1 << 17) | (1 << 21)).to_string();
    let route: Arc<Route> = Arc::new(move |m: &str, p: &str, _b: &str| match (m, p) {
        ("GET", x) if x == format!("/servers/{SV}/channels") => (200, json!([{ "channel_id": C, "server_id": SV, "kind": "text", "name": "general", "position": 0, "latest_epoch": 66, "my_permissions": perms, "view_scope": "all" }]).to_string()),
        ("GET", x) if x.starts_with(&format!("/channels/{C}/messages")) => (200, Value::Array(rows.clone()).to_string()),
        ("GET", x) if x.contains("/members/peer/devices") => (200, json!([{ "device_id": "peer-dev", "identity_pub_b64": holder_pub() }]).to_string()),
        ("POST", x) if x.ends_with("/key-request") || x.ends_with("/key-requests") => (200, json!({ "latest_epoch": 66 }).to_string()),
        _ => (200, "[]".into()),
    });
    let port = serve(log.clone(), route).await;
    let e = engine_on(port);
    let _ = e.refresh_server_layout(SV).await;
    let _ = e.sync_channel(SV, C, None).await;
    let asks: Vec<String> = log.lock().unwrap().iter().filter(|l| l.contains(&format!("/channels/{C}/key-request"))).cloned().collect();
    eprintln!("[signin-keys] row-driven asks: {asks:?}");
    let body: Value = serde_json::from_str(asks.first().expect("the page's waiting rows filed an ask").splitn(3, ' ').nth(2).unwrap()).unwrap();
    let epochs: Vec<u64> = body["epochs"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert!(epochs.contains(&10), "the rows' epoch: {epochs:?}");
    assert!(epochs.contains(&66), "and the channel's newest, which sending and the live feed need: {epochs:?}");
}

#[test]
fn the_row_ask_adds_the_listed_latest_only_when_it_is_not_held() {
    use crate::key_prefetch::row_ask_latest;
    assert_eq!(row_ask_latest(Some(66), &[]), Some(66));
    assert_eq!(row_ask_latest(Some(66), &[66]), None);
    assert_eq!(row_ask_latest(Some(0), &[]), None, "never minted");
    assert_eq!(row_ask_latest(None, &[]), None, "no layout: the ask stays as it was");
}

// ── calm progress: keys that wait on the server read as "received", not "no one answered" ─────────

#[test]
fn keys_waiting_for_the_next_pull_hold_the_received_copy_and_keep_the_banner_away() {
    use crate::key_wait_pane::{derive_stage, give_up_at, next_banner, BannerInput, Signals, Stage, ARRIVING_FRESH_MS, STALL_MS};
    let shown = 1_000_000;
    let mut s = Signals { request_ack_seq: 1, first_request_ack_at: Some(shown), ..Default::default() };
    assert_eq!(derive_stage(&s, shown, shown + STALL_MS + 1), Stage::Stalled, "control: nothing arrived -> 'no one has answered'");
    s.keys_arriving_at = Some(shown + STALL_MS);
    assert_eq!(derive_stage(&s, shown, shown + STALL_MS + 1), Stage::Received);
    assert!(give_up_at(&s, shown) >= shown + 2 * STALL_MS, "the layer does not hand over to the banner while keys are being installed");
    let banner = |now| next_banner(&BannerInput { wanted: true, layer_up: false, gave_up: false, waiting_since: Some(shown), now, signals: &s, latched: false });
    assert!(!banner(shown + STALL_MS + 1));
    // Not confirmed by a later pull: back to the honest copy.
    assert_eq!(derive_stage(&s, shown, shown + STALL_MS + ARRIVING_FRESH_MS + 1), Stage::Stalled);
    assert!(banner(shown + STALL_MS + ARRIVING_FRESH_MS + 1));
}
