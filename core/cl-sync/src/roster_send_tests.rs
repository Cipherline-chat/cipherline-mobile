//! The recipient list a send encrypts to must not go stale (lane recipient-roster).
//!
//! Before: the conversation's device list was cached for 10 minutes and reused by every send, so a
//! friend's (or this account's own) brand-new device got NOTHING until the app restarted — for ordinary
//! DM and group messages alike — while the server, which announces nobody else's new device, said
//! nothing. Desktop reads the list for every send. These tests drive the real send path against a tiny
//! HTTP server whose device list changes between sends.
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use zeroize::Zeroizing;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cl_crypto::identity;
use cl_store::repo;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::engine::{keys as k, Engine, EngineConfig};

/// A recipient device as the server knows it: its public bundle, its real private keys (so a test can open what was
/// sent to it) and the pool of one-time prekeys the server may still hand out.
#[derive(Clone)]
struct Dev {
    user: String, id: String, identity: String, spk: String, sig: String,
    spk_priv: Zeroizing<[u8; 32]>,
    /// id -> private, for opening.
    otp_privs: Arc<Vec<(u32, Zeroizing<[u8; 32]>)>>,
    /// Unclaimed (id, pub): the server pops one per `claim_otp=1` read.
    pool: Arc<Mutex<VecDeque<(u64, String)>>>,
}

fn dev(user: &str, id: &str) -> Dev { dev_with(user, id, 5) }

fn dev_with(user: &str, id: &str, otps: usize) -> Dev {
    let key = cl_crypto::keys::generate_ed25519();
    let b = identity::generate_bundle(&key);
    let used: Vec<_> = b.one_time_prekeys.iter().take(otps).collect();
    Dev {
        user: user.into(), id: id.into(), identity: b.identity_key_pub_b64, spk: b.signed_prekey.pub_b64, sig: b.signed_prekey.sig_b64,
        spk_priv: b.signed_prekey.private.clone(),
        otp_privs: Arc::new(used.iter().map(|o| (o.id, o.private.clone())).collect()),
        pool: Arc::new(Mutex::new(used.iter().map(|o| (o.id as u64, o.pub_b64.clone())).collect())),
    }
}

impl Dev {
    /// Try to open `envelope_b64` as device `self`'s entry but with `other`'s private keys (must fail).
    fn open_as(&self, other: &Dev, envelope_b64: &str) -> Result<cl_crypto::envelope::Decrypted, cl_crypto::envelope::EnvelopeError> {
        cl_crypto::envelope::decrypt_v3(envelope_b64, &self.id, other.spk_priv.as_ref(), |id| other.otp_privs.iter().find(|(i, _)| *i == id).map(|(_, p)| p.clone()))
    }
    /// Open an envelope as this device. The lookup answers only for prekeys this device still holds (and it never deletes: the caller does).
    fn open(&self, envelope_b64: &str) -> Result<cl_crypto::envelope::Decrypted, cl_crypto::envelope::EnvelopeError> {
        cl_crypto::envelope::decrypt_v3(envelope_b64, &self.id, self.spk_priv.as_ref(), |id| self.otp_privs.iter().find(|(i, _)| *i == id).map(|(_, p)| p.clone()))
    }
}

#[derive(Default)]
struct Net {
    roster: Mutex<Vec<Dev>>,
    /// recipient_device_ids of every POST /messages/send, in order.
    sends: Mutex<Vec<Vec<String>>>,
    /// ciphertext_b64 of every POST /messages/send, in order.
    envelopes: Mutex<Vec<String>>,
    /// The path+query of every roster read.
    reads: Mutex<Vec<String>>,
    roster_reads: AtomicU32,
    /// Status code for POST /messages/send.
    send_status: Mutex<u16>,
    /// `queued` the server answers with (None = number of ids).
    queued: Mutex<Option<u32>>,
}

async fn serve(net: Arc<Net>) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let net = net.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = vec![0u8; 65536];
                let (head, body) = loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 { return; }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..p]).to_string();
                        let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                        if buf.len() >= p + 4 + len { break (head, buf[p + 4..p + 4 + len].to_vec()); }
                    }
                };
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, path) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                let (code, out) = if m == "GET" && path.contains("/devices") {
                    net.roster_reads.fetch_add(1, Ordering::SeqCst);
                    net.reads.lock().unwrap().push(path.clone());
                    let claim = path.contains("claim_otp=1");
                    let r: Vec<Value> = net.roster.lock().unwrap().iter().map(|d| {
                        let mut v = json!({
                            "device_id": d.id, "user_id": d.user, "username": d.user, "spk_pub_b64": d.spk, "spk_id": 1, "sig_b64": d.sig, "identity_pub_b64": d.identity
                        });
                        // Like the API: one prekey per device, handed out once, only when asked, none when the pool is empty.
                        if claim {
                            if let Some((id, pubk)) = d.pool.lock().unwrap().pop_front() { v["otp_id"] = json!(id); v["otp_pub_b64"] = json!(pubk); }
                        }
                        v
                    }).collect();
                    (200, Value::Array(r).to_string())
                } else if m == "POST" && path.ends_with("/messages/send") {
                    let v: Value = serde_json::from_slice(&body).unwrap_or_default();
                    let ids: Vec<String> = v["recipient_device_ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()).unwrap_or_default();
                    net.sends.lock().unwrap().push(ids.clone());
                    net.envelopes.lock().unwrap().push(v["ciphertext_b64"].as_str().unwrap_or_default().to_owned());
                    let st = *net.send_status.lock().unwrap();
                    let q = net.queued.lock().unwrap().unwrap_or(ids.len() as u32);
                    (if st == 0 { 200 } else { st }, if st >= 400 { json!({ "message": "nope" }).to_string() } else { json!({ "ok": true, "queued": q, "dropped": 0, "received_at_server": "2026-01-01T00:00:00.000Z" }).to_string() })
                } else { (200, "{}".into()) };
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes()).await;
            });
        }
    });
    port
}

static DIRS: AtomicU32 = AtomicU32::new(0);

async fn alice(net: &Arc<Net>, kind: &str, other: Option<&str>) -> Arc<Engine> {
    let port = serve(net.clone()).await;
    let dir = std::env::temp_dir().join(format!("cl-roster-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
    let e = Engine::open(EngineConfig {
        db_path: None, db_key: [5; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: Some(dir),
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("me", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| {
        repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap();
        repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: kind.into(), title: None, other_user_id: other.map(str::to_owned), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap();
    });
    e.api.set_device_id(Some("my-dev".into()));
    e
}

/// Age the cached list as if it had been read `secs` ago (what time does to a long-lived app).
fn age_roster(e: &Engine, secs: u64) {
    let mut m = e.rosters.lock().unwrap();
    for (_, (at, _)) in m.iter_mut() { *at = Instant::now().checked_sub(Duration::from_secs(secs)).unwrap(); }
}

/// Flush until the outbox is empty. Queueing spawns a flush of its own, and a second `flush_outbox` coalesces into it and
/// returns at once, so one call proves nothing about the send having finished.
async fn drain(e: &Engine) {
    for _ in 0..100 {
        e.flush_outbox().await;
        if e.with_store(|s| repo::outbox_next_due(s.conn())).ok().flatten().is_none() {
            // The flush settles (ledger, counters) BEFORE it removes the item, so an empty outbox means settled.
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the outbox never emptied");
}

async fn send(e: &Engine, text: &str) -> String {
    let id = e.send_text("c", text).unwrap();
    drain(e).await;
    id
}

fn status(e: &Engine, id: &str) -> String {
    e.with_store(|s| repo::message(s.conn(), id)).unwrap().unwrap().status
}

fn last(net: &Net) -> Vec<String> {
    let mut v = net.sends.lock().unwrap().last().cloned().unwrap_or_default();
    v.sort();
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn a_friends_new_device_gets_the_next_dm_without_a_restart() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "one").await;
    assert_eq!(last(&net), vec!["bob-1"]);
    // Bob installs on a second device; nothing tells Alice. Time passes (still inside the old 10-minute cache).
    net.roster.lock().unwrap().push(dev("bob", "bob-2"));
    age_roster(&e, 60);
    let id = send(&e, "two").await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-1", "bob-2"], "the new device must be addressed (this failed before the fix: only bob-1)");
}

#[tokio::test(flavor = "multi_thread")]
async fn every_send_reads_the_list_fresh_with_its_own_claims() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "a").await; send(&e, "b").await; send(&e, "c").await;
    assert_eq!(net.roster_reads.load(Ordering::SeqCst), 3, "a claimed list is single-use: one read per message, never reused");
    assert!(net.reads.lock().unwrap().iter().all(|p| p.contains("claim_otp=1")), "{:?}", net.reads.lock().unwrap());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_in_a_group_is_addressed() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1"), dev("cara", "cara-1")];
    let e = alice(&net, "group", None).await;
    send(&e, "hi group").await;
    assert_eq!(last(&net), vec!["bob-1", "cara-1"]);
    net.roster.lock().unwrap().push(dev("cara", "cara-2"));
    age_roster(&e, 120);
    send(&e, "again").await;
    assert_eq!(last(&net), vec!["bob-1", "cara-1", "cara-2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn my_own_new_device_is_addressed_too() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "x").await;
    net.roster.lock().unwrap().push(dev("me", "my-2"));
    age_roster(&e, 60);
    send(&e, "y").await;
    assert_eq!(last(&net), vec!["bob-1", "my-2"], "self fan-out reaches this account's other new device");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_is_no_longer_encrypted_to() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1"), dev("bob", "bob-2")];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "x").await;
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
    net.roster.lock().unwrap().retain(|d| d.id != "bob-2");
    age_roster(&e, 60);
    send(&e, "y").await;
    assert_eq!(last(&net), vec!["bob-1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_identity_is_encrypted_to_the_new_key_and_still_warns() {
    let net = Arc::new(Net::default());
    let old = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![old.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    // Alice has verified Bob's current key out of band.
    e.with_store(|s| repo::set_pin(s.conn(), "bob", "bob-1", &old.identity, 1)).unwrap();
    e.with_store(|s| repo::meta_set(s.conn(), "verified_keys:bob", &json!([old.identity]).to_string())).unwrap();
    send(&e, "x").await;
    // Bob reinstalls: a new device with new keys; the old one is gone.
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-new")];
    age_roster(&e, 60);
    // sec-crypto C-01: a VERIFIED contact's never-vouched device is no longer sent to silently. The send is held until the person
    // answers; the answer (dismiss, or verifying the new key) releases it and it is then encrypted to the new key.
    let id = e.send_text("c", "y").unwrap();
    e.flush_outbox().await;
    for _ in 0..200 { if e.identity_warning_users().contains(&"bob".to_string()) { break; } tokio::time::sleep(Duration::from_millis(25)).await; }
    assert_eq!(status(&e, &id), "pending");
    assert_eq!(net.sends.lock().unwrap().len(), 1, "nothing was encrypted to the unvouched device");
    // The DM-only identity warning for a verified contact still fires (a never-vouched device).
    assert!(e.identity_watch("c").await, "a warning stands");
    assert!(e.identity_warning_users().contains(&"bob".to_string()));
    e.resolve_identity_warning("bob", "dismiss").unwrap();
    drain(&e).await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-new"]);
}

// ── one-time prekeys: claimed per send, used once, falling back when the pool is empty ────────────────

fn opened(net: &Net, device: &Dev, n: usize) -> cl_crypto::envelope::Decrypted {
    device.open(&net.envelopes.lock().unwrap()[n]).expect("the device must open its envelope")
}

#[tokio::test(flavor = "multi_thread")]
async fn each_message_mixes_in_a_different_one_time_prekey_and_the_recipient_can_open_it() {
    let net = Arc::new(Net::default());
    let bob = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![bob.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    for t in ["one", "two", "three"] { send(&e, t).await; }
    let ids: Vec<u32> = (0..3).map(|n| opened(&net, &bob, n).otp_consumed.expect("a prekey was mixed in")).collect();
    let mut uniq = ids.clone();
    uniq.sort(); uniq.dedup();
    assert_eq!(uniq.len(), 3, "a one-time prekey is used for exactly one message: {ids:?}");
    assert!(opened(&net, &bob, 0).content_json.contains("one"));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_recipient_device_gets_its_own_prekey() {
    let net = Arc::new(Net::default());
    let (b1, b2) = (dev("bob", "bob-1"), dev("bob", "bob-2"));
    *net.roster.lock().unwrap() = vec![b1.clone(), b2.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "x").await;
    let (o1, o2) = (opened(&net, &b1, 0), opened(&net, &b2, 0));
    assert!(o1.otp_consumed.is_some() && o2.otp_consumed.is_some());
    // Claimed from two different pools: neither device's wrap can be opened with the other's key.
    assert!(b1.open_as(&b2, &net.envelopes.lock().unwrap()[0]).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_empty_pool_falls_back_to_the_signed_prekey_and_still_delivers() {
    let net = Arc::new(Net::default());
    let bob = dev_with("bob", "bob-1", 0);
    *net.roster.lock().unwrap() = vec![bob.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    let mut rx = e.subscribe();
    let id = send(&e, "no prekeys left").await;
    assert_eq!(status(&e, &id), "sent");
    let d = opened(&net, &bob, 0);
    assert_eq!(d.otp_consumed, None, "signed-prekey-only wrap");
    let raw = cl_crypto::encoding::from_b64(&net.envelopes.lock().unwrap()[0]).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("otp_id"));
    let mut said = false;
    while let Ok(ev) = rx.try_recv() { if let crate::engine::EngineEvent::Diagnostic(m) = ev { said |= m.contains("no one-time prekey"); } }
    assert!(said, "the downgrade is visible, as on desktop");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pool_that_runs_out_mid_conversation_degrades_per_device_not_per_message() {
    let net = Arc::new(Net::default());
    let bob = dev_with("bob", "bob-1", 2);
    *net.roster.lock().unwrap() = vec![bob.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    for t in ["1", "2", "3"] { send(&e, t).await; }
    let used: Vec<Option<u32>> = (0..3).map(|n| opened(&net, &bob, n).otp_consumed).collect();
    assert!(used[0].is_some() && used[1].is_some() && used[2].is_none(), "{used:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shared_cache_never_holds_a_claimed_prekey() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "x").await;
    let cache = e.rosters.lock().unwrap();
    let (_, list) = cache.get("c").expect("the read refreshed the cache");
    assert!(!list.is_empty() && list.iter().all(|d| d.otp_id.is_none() && d.otp_pub_b64.is_none()));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_retried_send_claims_again_and_never_reuses_the_first_prekey() {
    let net = Arc::new(Net::default());
    let bob = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![bob.clone()];
    *net.send_status.lock().unwrap() = 503; // the POST fails after the claim was spent
    let e = alice(&net, "dm", Some("bob")).await;
    let id = e.send_text("c", "retry me").unwrap();
    for _ in 0..100 { if !net.sends.lock().unwrap().is_empty() { break; } tokio::time::sleep(Duration::from_millis(50)).await; }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(status(&e, &id), "pending");
    *net.send_status.lock().unwrap() = 0;
    tokio::time::sleep(Duration::from_millis(2600)).await; // the outbox's first backoff
    drain(&e).await;
    assert_eq!(status(&e, &id), "sent");
    let n = net.envelopes.lock().unwrap().len();
    assert!(n >= 2, "attempted twice");
    let first = opened(&net, &bob, 0).otp_consumed.unwrap();
    let last_used = opened(&net, &bob, n - 1).otp_consumed.unwrap();
    assert_ne!(first, last_used, "the retry claimed a fresh prekey");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_dm_with_no_recipient_device_fails_visibly_like_desktop_and_is_not_retried_forever() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![]; // a friend who has registered nothing, OR one who blocked me: the API answers [] for both
    let e = alice(&net, "dm", Some("bob")).await;
    let id = send(&e, "hello?").await;
    // Desktop's `encryptForDevices` throws NO_ELIGIBLE_DEVICES and the delivery queue shows "Not delivered" with Retry.
    assert_eq!(status(&e, &id), "failed");
    assert_eq!(e.send_failure_reason(&id).as_deref(), Some("Not delivered"));
    assert!(net.sends.lock().unwrap().is_empty(), "nothing is posted");
    assert!(e.with_store(|s| repo::outbox_next_due(s.conn())).ok().flatten().is_none(), "and nothing keeps retrying (the user's Retry re-queues it)");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_roster_nobody_of_which_can_be_wrapped_for_fails_visibly_too() {
    let net = Arc::new(Net::default());
    let mut bad = dev("bob", "bob-1");
    bad.sig = cl_crypto::encoding::b64(&[7u8; 64]); // the signed prekey does not verify (desktop WRAP_NONE)
    *net.roster.lock().unwrap() = vec![bad];
    let e = alice(&net, "dm", Some("bob")).await;
    let mut rx = e.subscribe();
    let id = send(&e, "x").await;
    assert_eq!(status(&e, &id), "failed");
    assert_eq!(e.send_failure_reason(&id).as_deref(), Some("Not delivered"));
    assert!(net.sends.lock().unwrap().is_empty());
    let mut said = false;
    while let Ok(ev) = rx.try_recv() { if let crate::engine::EngineEvent::Diagnostic(m) = ev { said |= m.contains("could not wrap"); } }
    assert!(said);
}

// Hostile roster rows: the server decides what a device row says.

fn zero_pub() -> String { cl_crypto::encoding::b64(&[0u8; 32]) }

#[tokio::test(flavor = "multi_thread")]
async fn a_low_order_or_garbage_one_time_prekey_falls_back_and_is_reported() {
    for bad in [zero_pub(), "!!!not base64!!!".to_string(), cl_crypto::encoding::b64(&[1u8; 5])] {
        let net = Arc::new(Net::default());
        let bob = dev_with("bob", "bob-1", 0);
        bob.pool.lock().unwrap().push_back((9, bad.clone()));
        *net.roster.lock().unwrap() = vec![bob.clone()];
        let e = alice(&net, "dm", Some("bob")).await;
        let mut rx = e.subscribe();
        let id = send(&e, "still delivered").await;
        assert_eq!(status(&e, &id), "sent", "{bad}");
        assert_eq!(opened(&net, &bob, 0).otp_consumed, None);
        let mut said = false;
        while let Ok(ev) = rx.try_recv() { if let crate::engine::EngineEvent::Diagnostic(m) = ev { said |= m.contains("unusable one-time prekey"); } }
        assert!(said, "a possible forced downgrade is reported ({bad})");
        assert_eq!(e.forward_secrecy_counts(), (0, 1));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_oversized_one_time_prekey_id_reads_as_absent_not_as_a_broken_roster() {
    let net = Arc::new(Net::default());
    let bob = dev_with("bob", "bob-1", 1);
    {
        let mut p = bob.pool.lock().unwrap();
        let (_, pubk) = p.pop_front().unwrap();
        p.push_back((4_294_967_296 + 3, pubk));
    }
    *net.roster.lock().unwrap() = vec![bob.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    let id = send(&e, "ok").await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(opened(&net, &bob, 0).otp_consumed, None, "no id that is not a u32 is ever wrapped under a truncated id");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_forward_secrecy_counters_add_up_across_sends() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev_with("bob", "bob-1", 2)];
    let e = alice(&net, "dm", Some("bob")).await;
    for t in ["1", "2", "3"] { send(&e, t).await; }
    assert_eq!(e.forward_secrecy_counts(), (2, 1));
}

// ── the status-emoji ledger: delivered means CONFIRMED, not queued ─────────────────────────

fn png() -> Vec<u8> {
    // A valid 1x1 PNG (magic bytes + IHDR/IDAT/IEND) — enough for sniffing and hashing.
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    v.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R', 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89]);
    v.extend_from_slice(&[0, 0, 0, 13, b'I', b'D', b'A', b'T', 0x78, 0x9C, 0x63, 0xF8, 0xFF, 0xFF, 0x3F, 0, 5, 0xFE, 2, 0xFE, 0xA7, 0x35, 0x81, 0x84]);
    v.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    v
}

fn befriend(e: &Engine) {
    let f = crate::friends::Friends { accepted: vec![crate::friends::Person { user_id: "bob".into(), username: "bob".into(), discriminator: Some(1), friend_table_id: "f".into(), at: None, ..Default::default() }], ..Default::default() };
    e.with_store(|s| repo::meta_set(s.conn(), "friends_cache_v1", &serde_json::to_string(&f).unwrap())).unwrap();
}

fn ledger_has_bob(e: &Engine, emoji: &str) -> bool {
    let l: serde_json::Map<String, Value> = e.meta("emoji_share:ledger").ok().flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    l.get(emoji).and_then(|m| m.get("bob")).is_some()
}

async fn share_setup(net: &Arc<Net>) -> (Arc<Engine>, String) {
    let e = alice(net, "dm", Some("bob")).await;
    befriend(&e);
    let m = e.add_my_emoji("sparkle", &png()).unwrap();
    (e, m.id)
}

#[tokio::test(flavor = "multi_thread")]
async fn queued_is_not_delivered_the_ledger_waits_for_the_confirmed_send() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let (e, id) = share_setup(&net).await;
    // Hold the outbox gate while queueing: the flush the share kicks off cannot run (it would otherwise race the assertions
    // below and, on a loaded machine, legitimately finish first).
    let gate = e.outbox_gate.lock().await;
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1);
    assert!(!ledger_has_bob(&e, &id), "queueing must not mark the friend as having it");
    // While it is in flight a second share does not queue a duplicate.
    assert_eq!(e.share_personal_emoji_with_friends(&id), 0);
    drop(gate);
    drain(&e).await;
    assert_eq!(last(&net), vec!["bob-1"], "addressed to the friend's device only");
    assert!(ledger_has_bob(&e, &id), "confirmed send -> delivered");
    assert_eq!(e.share_personal_emoji_with_friends(&id), 0, "inside the 30 days nothing is re-sent");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_share_to_a_friend_with_only_a_stale_roster_still_reaches_the_new_device() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let (e, id) = share_setup(&net).await;
    send(&e, "warm the roster").await;
    net.roster.lock().unwrap().push(dev("bob", "bob-2"));
    age_roster(&e, 60);
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1);
    drain(&e).await;
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
    assert!(ledger_has_bob(&e, &id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_friend_with_no_device_is_skipped_and_not_recorded() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("me", "my-2")]; // Bob has registered nothing
    let (e, id) = share_setup(&net).await;
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1);
    drain(&e).await;
    assert!(net.sends.lock().unwrap().is_empty(), "nothing is sent to my own devices either");
    assert!(!ledger_has_bob(&e, &id), "not delivered, so not recorded: a later share reaches his first device");
    // He registers a device; the next share goes out.
    net.roster.lock().unwrap().push(dev("bob", "bob-1"));
    age_roster(&e, 60);
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1);
    drain(&e).await;
    assert_eq!(last(&net), vec!["bob-1"]);
    assert!(ledger_has_bob(&e, &id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_queued_nothing_is_not_a_delivery() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    *net.queued.lock().unwrap() = Some(0);
    let (e, id) = share_setup(&net).await;
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1);
    drain(&e).await;
    assert!(!ledger_has_bob(&e, &id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_share_is_forgotten_so_the_next_one_retries() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    *net.send_status.lock().unwrap() = 403;
    let (e, id) = share_setup(&net).await;
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1);
    drain(&e).await;
    assert!(!ledger_has_bob(&e, &id));
    *net.send_status.lock().unwrap() = 0;
    assert_eq!(e.share_personal_emoji_with_friends(&id), 1, "no stale in-flight marker blocks the retry");
    drain(&e).await;
    assert!(ledger_has_bob(&e, &id));
}

#[test]
fn the_ledger_expires_after_30_days_and_stays_bounded() {
    use crate::personal_emoji::{ledger_has, ledger_record};
    let day = 24 * 60 * 60 * 1000;
    let l = ledger_record(Default::default(), "p_a", "bob", 1_000);
    assert!(ledger_has(&l, "p_a", "bob", 1_000 + 29 * day));
    assert!(!ledger_has(&l, "p_a", "bob", 1_000 + 31 * day), "a delivery older than 30 days is re-sent");
    let mut l = l;
    for i in 0..120 { l = ledger_record(l, &format!("p_{i}"), "bob", 2_000 + i); }
    assert!(l.len() <= 100, "bounded");
    let l = ledger_record(l, "p_new", "bob", 40 * day);
    assert!(!l.contains_key("p_a") && l.contains_key("p_new"), "expired rows are dropped on record");
}

#[tokio::test(flavor = "multi_thread")]
async fn device_events_and_friend_removal_drop_every_cached_list() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    let e = alice(&net, "dm", Some("bob")).await;
    send(&e, "x").await;
    assert!(!e.rosters.lock().unwrap().is_empty());
    e.on_gateway_event(cl_net::gateway::GatewayEvent::Event { name: "device:linked".into(), data: json!({ "device_id": "d", "device_name": "n" }) });
    assert!(e.rosters.lock().unwrap().is_empty(), "my own device list changed");
    send(&e, "y").await;
    assert!(!e.rosters.lock().unwrap().is_empty());
    e.on_social_event("friend:removed", &json!({}));
    assert!(e.rosters.lock().unwrap().is_empty());
}

// ── sec-fix-core H1: the server authors the device list, so it is compared with the pins ───────────────────

fn pin_and_verify(e: &Engine, d: &Dev, verified: bool) {
    e.with_store(|s| repo::set_pin(s.conn(), &d.user, &d.id, &d.identity, 1)).unwrap();
    if verified { e.with_store(|s| repo::meta_set(s.conn(), &format!("verified_keys:{}", d.user), &json!([d.identity]).to_string())).unwrap(); }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_swaps_the_key_of_a_pinned_device_of_a_verified_contact_gets_nothing_encrypted() {
    let net = Arc::new(Net::default());
    let real = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![real.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &real, true);
    send(&e, "fine").await;
    assert_eq!(net.sends.lock().unwrap().len(), 1);
    // The server now lists the SAME device id with a different key (its own).
    let attacker = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![attacker];
    age_roster(&e, 60);
    let id = e.send_text("c", "secret").unwrap();
    e.flush_outbox().await;
    // The flush the send itself kicked off may hold the gate; wait (on the condition, not on time) until the hold was decided.
    for _ in 0..200 { if e.identity_warning_users().contains(&"bob".to_string()) { break; } tokio::time::sleep(Duration::from_millis(25)).await; }
    assert_eq!(net.sends.lock().unwrap().len(), 1, "nothing was encrypted to the swapped key");
    assert_eq!(status(&e, &id), "pending", "the message is held, not failed or dropped");
    assert!(e.identity_warning_users().contains(&"bob".to_string()), "the banner is raised from the core, with no screen involved");
    assert_eq!(e.with_store(|s| repo::pin(s.conn(), "bob", "bob-1")).unwrap().as_deref(), Some(real.identity.as_str()), "the directory never rewrote the pin");
    // Acknowledging re-pins the new key (an explicit act); the held message then goes out.
    e.resolve_identity_warning("bob", "acknowledge").unwrap();
    drain(&e).await;
    assert_eq!(status(&e, &id), "sent");
}

/// security-1 F-02: call keys travel through `send_control_to`, which skipped the hold ordinary messages get.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_key_is_not_wrapped_to_a_swapped_key_of_a_verified_contact_either() {
    let net = Arc::new(Net::default());
    let real = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![real.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &real, true);
    let content = json!({ "type": "call_key", "call_id": "k1", "e2ee_key_b64": cl_crypto::encoding::b64(&[7u8; 32]) });
    assert_eq!(e.send_control_to("c", &content, None).await.unwrap(), 1, "control: the honest list gets the key");
    assert_eq!(net.sends.lock().unwrap().len(), 1);
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")]; // same device id, the server's own key
    age_roster(&e, 60);
    assert!(e.send_control_to("c", &content, None).await.is_err(), "held, like a message");
    assert_eq!(net.sends.lock().unwrap().len(), 1, "nothing was wrapped to the swapped key");
}

#[tokio::test(flavor = "multi_thread")]
async fn for_an_unverified_contact_a_swapped_key_warns_but_still_sends_like_desktop() {
    let net = Arc::new(Net::default());
    let real = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![real.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &real, false);
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1")];
    age_roster(&e, 60);
    let id = send(&e, "hi").await;
    assert_eq!(status(&e, &id), "sent");
    assert!(e.identity_warning_users().contains(&"bob".to_string()));
    assert_eq!(e.with_store(|s| repo::pin(s.conn(), "bob", "bob-1")).unwrap().as_deref(), Some(real.identity.as_str()));
    // The directory-sourced warning is session-only: nothing durable was written.
    assert!(e.with_store(|s| repo::meta_get(s.conn(), "identity_warn:bob")).unwrap().is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_device_added_by_the_server_is_never_pinned_from_the_directory() {
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1"), dev("bob", "bob-ghost"), dev("me", "my-2")];
    let e = alice(&net, "dm", Some("bob")).await;
    let id = send(&e, "hi").await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-1", "bob-ghost", "my-2"], "unverified contact + own new device: desktop parity, fan-out unchanged");
    assert!(e.with_store(|s| repo::pin(s.conn(), "bob", "bob-ghost")).unwrap().is_none(), "a directory row never creates a pin");
    assert!(e.with_store(|s| repo::pin(s.conn(), "bob", "bob-1")).unwrap().is_none());
    e.identity_watch("c").await;
    assert!(e.with_store(|s| repo::pin(s.conn(), "bob", "bob-1")).unwrap().is_none(), "identity_watch is read-only against the pins");
}


// ── sec-crypto C-01: a NEW device of a VERIFIED contact is held (DM only), call keys included ──────────────────

/// Alice verified Bob's only device (`bob-1`), then the server lists a second one.
async fn verified_bob_with_new_device() -> (Arc<Net>, Arc<Engine>, Dev) {
    let net = Arc::new(Net::default());
    let b1 = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![b1.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &b1, true);
    send(&e, "before").await;
    assert_eq!(last(&net), vec!["bob-1"]);
    let b2 = dev("bob", "bob-2");
    net.roster.lock().unwrap().push(b2.clone());
    age_roster(&e, 60);
    (net, e, b2)
}

async fn wait_warning(e: &Engine) {
    for _ in 0..200 { if e.identity_warning_users().contains(&"bob".to_string()) { return; } tokio::time::sleep(Duration::from_millis(25)).await; }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_device_of_a_verified_contact_is_held_warned_and_gets_nothing() {
    let (net, e, _b2) = verified_bob_with_new_device().await;
    let id = e.send_text("c", "secret").unwrap();
    e.flush_outbox().await;
    wait_warning(&e).await;
    assert_eq!(net.sends.lock().unwrap().len(), 1, "nothing at all was sent, not even to the vouched device");
    assert_eq!(status(&e, &id), "pending");
    let w = e.identity_warning("bob", "Bob").expect("the banner");
    assert_eq!((w.verdict.as_str(), w.device_id.as_str()), ("new_device", "bob-2"));
    assert!(!w.severe && w.message.contains("verify Bob again"), "{}", w.message);
    assert!(e.with_store(|s| repo::meta_get(s.conn(), "identity_warn:bob")).unwrap().is_none(), "directory-sourced: never durable");
    assert!(e.with_store(|s| repo::pin(s.conn(), "bob", "bob-2")).unwrap().is_none(), "never pinned from a directory row");
}

#[tokio::test(flavor = "multi_thread")]
async fn re_verifying_releases_the_hold_and_the_new_device_then_receives() {
    let (net, e, b2) = verified_bob_with_new_device().await;
    let id = e.send_text("c", "hello").unwrap();
    e.flush_outbox().await;
    wait_warning(&e).await;
    assert_eq!(status(&e, &id), "pending");
    // The person compares and verifies both devices: the set now covers the new key.
    let both = vec![dev_key(&e, "bob-1"), b2.identity.clone()];
    e.write_verified_set("bob", both).unwrap();
    e.after_verified("bob");
    drain(&e).await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
    assert!(e.identity_warning("bob", "Bob").is_none());
}

fn dev_key(e: &Engine, device: &str) -> String { e.with_store(|s| repo::pin(s.conn(), "bob", device)).unwrap().unwrap() }

#[tokio::test(flavor = "multi_thread")]
async fn dismissing_the_banner_answers_exactly_that_key() {
    let (net, e, _b2) = verified_bob_with_new_device().await;
    let id = e.send_text("c", "x").unwrap();
    e.flush_outbox().await;
    wait_warning(&e).await;
    e.resolve_identity_warning("bob", "dismiss").unwrap();
    drain(&e).await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
    // A THIRD device is a different key: held again.
    net.roster.lock().unwrap().push(dev("bob", "bob-3"));
    age_roster(&e, 60);
    let id3 = e.send_text("c", "y").unwrap();
    e.flush_outbox().await;
    wait_warning(&e).await;
    assert_eq!(status(&e, &id3), "pending");
    assert_eq!(net.sends.lock().unwrap().len(), 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_key_leaves_out_the_new_device_but_does_not_abort() {
    let (net, e, _b2) = verified_bob_with_new_device().await;
    let content = json!({ "type": "call_key", "call_id": "k1", "e2ee_key_b64": cl_crypto::encoding::b64(&[7u8; 32]) });
    // Messages stay held (owner rule); a call key goes to the vouched device only. It used to abort for both.
    assert_eq!(e.send_control_to("c", &content, None).await.unwrap(), 1, "the vouched device gets the key");
    assert_eq!(last(&net), vec!["bob-1"], "nothing was wrapped to the new device");
}

#[tokio::test(flavor = "multi_thread")]
async fn groups_and_unverified_contacts_are_unchanged() {
    // Group: a never-vouched device of someone the person verified in a DM gets the message, with no warning (DM-only rule).
    let net = Arc::new(Net::default());
    let b1 = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![b1.clone(), dev("bob", "bob-2")];
    let e = alice(&net, "group", None).await;
    pin_and_verify(&e, &b1, true);
    let id = send(&e, "hi group").await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
    assert!(e.identity_warning_users().is_empty());
    // Unverified DM contact: the new device is addressed at once (desktop parity).
    let net = Arc::new(Net::default());
    *net.roster.lock().unwrap() = vec![dev("bob", "bob-1"), dev("bob", "bob-2")];
    let e = alice(&net, "dm", Some("bob")).await;
    let id = send(&e, "hi").await;
    assert_eq!(status(&e, &id), "sent");
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
    assert!(e.identity_warning_users().is_empty());
}

// ── stale peer devices (mirrors desktop `keyVerification.reconcileWithPublished`) ──

fn pins_of(e: &Engine, user: &str) -> Vec<String> {
    e.with_store(|s| -> cl_store::Result<Vec<String>> {
        let mut st = s.conn().prepare("SELECT device_id FROM identity_pins WHERE user_id = ?1 ORDER BY device_id")?;
        let rows = st.query_map([user], |r| r.get::<_, String>(0))?.collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }).unwrap()
}

async fn relist(e: &Engine) { age_roster(e, 60); e.roster("c", Duration::from_secs(5)).await.unwrap(); }

/// The report: a contact whose machines were re-registered read "Partly verified (1/14)" with 2 alive.
#[tokio::test(flavor = "multi_thread")]
async fn a_contacts_trust_count_follows_the_servers_list_not_every_device_ever_seen() {
    let net = Arc::new(Net::default());
    let (b1, b2) = (dev("bob", "bob-1"), dev("bob", "bob-2"));
    *net.roster.lock().unwrap() = vec![b1.clone(), b2.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &b1, true);
    e.with_store(|s| repo::set_pin(s.conn(), "bob", "bob-2", &b2.identity, 1)).unwrap();
    for i in 0..12 { e.with_store(|s| repo::set_pin(s.conn(), "bob", &format!("dead-{i}"), &format!("DEADKEY{i}"), 1)).unwrap(); }
    assert_eq!(e.contact_trust("bob").device_count, 14, "before any listing every pin counts (as before)");
    relist(&e).await;
    let t = e.contact_trust("bob");
    assert_eq!((t.level, t.verified_count, t.device_count), ("partially_verified", 1, 2), "1 of 2, not 1 of 14");
    assert_eq!(pins_of(&e, "bob"), vec!["bob-1", "bob-2"], "the 12 unverified dead pins were deleted");
}

/// A VERIFIED pin of a device the server stopped listing is kept (not counted), so a hostile server cannot erase the verified state.
#[tokio::test(flavor = "multi_thread")]
async fn a_verified_pin_of_an_unlisted_device_is_kept_but_not_counted_and_comes_back_if_relisted() {
    let net = Arc::new(Net::default());
    let old = dev("bob", "bob-old");
    let fresh = dev("bob", "bob-new");
    *net.roster.lock().unwrap() = vec![fresh.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &old, true);
    relist(&e).await;
    assert_eq!(pins_of(&e, "bob"), vec!["bob-old"], "the verified pin survives (the new device is not pinned from a directory row)");
    assert_eq!(e.verified_set("bob"), vec![old.identity.clone()], "the verified set is untouched");
    let t = e.contact_trust("bob");
    assert_eq!(t.device_count, 0, "the gone device is not counted");
    // The server lists it again with the same key: counted and verified again, nothing was lost.
    *net.roster.lock().unwrap() = vec![fresh.clone(), old.clone()];
    relist(&e).await;
    let t = e.contact_trust("bob");
    assert_eq!((t.level, t.verified_count, t.device_count), ("verified", 1, 1));
}

/// A listing that names none of the peer's devices is not evidence they are all gone.
#[tokio::test(flavor = "multi_thread")]
async fn an_empty_listing_prunes_nothing() {
    let net = Arc::new(Net::default());
    let b1 = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![b1.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    e.with_store(|s| repo::set_pin(s.conn(), "bob", "bob-1", &b1.identity, 1)).unwrap();
    relist(&e).await;
    *net.roster.lock().unwrap() = vec![];
    relist(&e).await;
    assert_eq!(pins_of(&e, "bob"), vec!["bob-1"]);
    assert_eq!(e.contact_trust("bob").device_count, 1);
}

/// Contacts are scoped: pruning bob's pins never touches carol's.
#[tokio::test(flavor = "multi_thread")]
async fn pruning_is_scoped_to_the_listed_contact() {
    let net = Arc::new(Net::default());
    let b1 = dev("bob", "bob-1");
    *net.roster.lock().unwrap() = vec![b1.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    e.with_store(|s| repo::set_pin(s.conn(), "carol", "carol-old", "CK", 1)).unwrap();
    relist(&e).await;
    assert_eq!(pins_of(&e, "carol"), vec!["carol-old"]);
}

/// The call that never got a key: the contact was verified once at keys that no longer exist, every listed device is now "unvouched".
#[tokio::test(flavor = "multi_thread")]
async fn a_call_key_is_not_blocked_when_a_verified_contact_has_only_unvouched_devices() {
    let net = Arc::new(Net::default());
    let (old, fresh) = (dev("bob", "bob-old"), dev("bob", "bob-new"));
    *net.roster.lock().unwrap() = vec![fresh.clone()];
    let e = alice(&net, "dm", Some("bob")).await;
    pin_and_verify(&e, &old, true);
    let content = json!({ "type": "call_key", "call_id": "k1", "e2ee_key_b64": cl_crypto::encoding::b64(&[7u8; 32]) });
    let sent = e.send_control_counted("c", &content, None).await.expect("not aborted");
    assert_eq!((sent.devices, sent.other_user_devices, sent.held_out), (0, 0, 1), "left out, and said so, so a call start does not read as a failed send");
    assert!(net.sends.lock().unwrap().is_empty(), "nothing was wrapped to the unvouched device");
    wait_warning(&e).await;
    assert!(e.identity_warning_users().contains(&"bob".to_string()), "the banner is still raised");
}

/// The late joiner's own request is answered even though its device was never verified.
#[tokio::test(flavor = "multi_thread")]
async fn the_device_that_asks_for_the_call_key_is_answered_and_others_are_still_left_out() {
    let (net, e, _b2) = verified_bob_with_new_device().await;
    net.roster.lock().unwrap().push(dev("bob", "bob-3"));
    age_roster(&e, 60);
    let content = json!({ "type": "call_key", "call_id": "k1", "e2ee_key_b64": cl_crypto::encoding::b64(&[7u8; 32]) });
    assert_eq!(e.send_control_answering("c", &content, "bob", "bob-2").await.unwrap(), 2, "bob-1 (verified) and the asker bob-2; bob-3 never asked");
    assert_eq!(last(&net), vec!["bob-1", "bob-2"]);
}
