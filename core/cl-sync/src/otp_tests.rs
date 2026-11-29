//! One-time prekeys on the RECEIVE side and the pool's upkeep (lane recipient-roster-2): a prekey that opened a
//! message is deleted with it and can never open another; a signed-prekey-only message leaves the pool alone; the
//! pool is topped up exactly the way desktop's `generateRotationBundle` does it.
use cl_crypto::envelope::{self, EnvelopeError, RecipientDevice, SenderIdentity};
use cl_net::dto::KeyStatus;
use cl_store::repo;

use crate::account::{may_retire_otp, KeyUploadPlan, SERVER_ENVELOPE_RETENTION_MS};
use crate::engine::{keys as k, Engine, EngineConfig};

fn engine() -> std::sync::Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: None, db_key: [6; 32],
        api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: None,
    }).unwrap();
    e.ensure_identity().unwrap();
    e.with_store(|s| { repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap(); repo::meta_set(s.conn(), k::USER_ID, "me").unwrap(); repo::meta_set(s.conn(), "otp_republish_v1", "1").unwrap(); });
    e
}

/// An envelope from a stranger-key sender to `e`'s device, optionally mixing in this device's OTP `otp`.
fn envelope_to(e: &Engine, otp: Option<u32>) -> String {
    let (spk, otp_pub) = e.with_store(|s| {
        let spk = repo::signed_prekeys(s.conn()).unwrap().into_iter().next().unwrap();
        let o = otp.map(|id| { let p = repo::prekey(s.conn(), "otp", id).unwrap().unwrap(); (id, p.pub_b64) });
        (spk, o)
    });
    let me = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: otp_pub };
    let key = cl_crypto::keys::generate_ed25519();
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let sender = SenderIdentity { signing_key: &key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    envelope::encrypt_for_devices(r#"{"type":"text","text":"hi"}"#, &sender, &[me], None).unwrap().envelope_b64
}

fn otp_count(e: &Engine) -> u32 { e.with_store(|s| repo::prekey_count(s.conn(), "otp")).unwrap() }

fn settle_in_store(e: &Engine, d: &envelope::Decrypted) {
    e.with_store(|s| { let c = s.conn(); crate::pipeline::settle(c, d, 1).unwrap(); });
}

#[test]
fn the_prekey_that_opened_a_message_is_deleted_and_opens_nothing_else() {
    let e = engine();
    let before = otp_count(&e);
    let env = envelope_to(&e, Some(7));
    let second_to_same_prekey = envelope_to(&e, Some(7));
    let d = e.open_envelope(&env, "my-dev").expect("opens with the held one-time prekey");
    assert_eq!(d.otp_consumed, Some(7));
    assert_eq!(otp_count(&e), before, "nothing is deleted before the message is stored");
    settle_in_store(&e, &d);
    assert_eq!(otp_count(&e), before - 1);
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 7)).unwrap().is_none(), "the private key is gone");
    // The same envelope can no longer be opened (no prekey, and its ephemeral key is in the replay ledger).
    assert!(e.open_envelope(&env, "my-dev").is_err());
    assert!(e.open_envelope(&second_to_same_prekey, "my-dev").is_err(), "a sender that (wrongly) reused the prekey for a second message gets an undecryptable one: forward secrecy holds");
}

#[test]
fn a_signed_prekey_only_message_opens_and_leaves_the_pool_alone() {
    let e = engine();
    let before = otp_count(&e);
    let d = e.open_envelope(&envelope_to(&e, None), "my-dev").unwrap();
    assert_eq!(d.otp_consumed, None);
    settle_in_store(&e, &d);
    assert_eq!(otp_count(&e), before);
}

#[test]
fn an_envelope_naming_a_prekey_we_do_not_hold_is_not_openable() {
    let e = engine();
    let env = envelope_to(&e, Some(3));
    e.with_store(|s| repo::delete_prekey(s.conn(), "otp", 3)).unwrap();
    assert!(matches!(e.open_envelope(&env, "my-dev"), Err(EnvelopeError::WrapAuthFailed) | Err(EnvelopeError::LowOrderPoint)), "no silent fallback to a key the sender did not use");
}

// ── replenishment ───────────────────────────────────────────────────────────────────────

fn status(remaining: u32, spk_age: f64, unclaimed: Option<Vec<u32>>, retired: Option<Vec<u32>>) -> KeyStatus {
    KeyStatus { otp_remaining: remaining, spk_age_days: spk_age, needs_rotation: remaining < 20 || spk_age >= 25.0, unclaimed_prekey_ids: unclaimed, retired_prekey_ids: retired }
}

fn upload(e: &Engine, st: &KeyStatus, now: i64) -> Option<(cl_crypto::identity::KeyBundle, Vec<u32>, KeyUploadPlan)> {
    let plan = e.plan_key_upload(st, now).unwrap()?;
    let id = e.identity().unwrap();
    let before: std::collections::HashSet<u32> = e.with_store(|s| repo::otp_ids(s.conn()).unwrap()).into_iter().collect();
    let prepared = e.prepare_upload(&id, 1, &plan, now).unwrap()?;
    e.mark_published(&prepared, now).unwrap();
    let after: std::collections::HashSet<u32> = e.with_store(|s| repo::otp_ids(s.conn()).unwrap()).into_iter().collect();
    let mut gone: Vec<u32> = before.difference(&after).copied().collect();
    gone.sort();
    Some((prepared.bundle, gone, plan))
}

fn ids(b: &cl_crypto::identity::KeyBundle) -> Vec<u32> { b.one_time_prekeys.iter().map(|p| p.id).collect() }

#[test]
fn a_healthy_pool_and_a_young_signed_prekey_upload_nothing() {
    let e = engine();
    assert!(upload(&e, &status(80, 3.0, Some((1..=80).collect()), Some(vec![])), cl_net::api::now_ms()).is_none());
    // The server's own flag alone (an old SPK by ITS clock) does not mint when this device's clock says the SPK is young.
    assert!(upload(&e, &status(80, 40.0, Some((1..=80).collect()), Some(vec![])), cl_net::api::now_ms()).is_none());
}

#[test]
fn a_pool_below_the_client_low_water_mark_mints_100_and_carries_what_is_still_offered() {
    let e = engine(); // holds OTPs 1..=100
    let now = cl_net::api::now_ms();
    age_otps(&e, &[1, 2, 3], 40); // minted 40 days ago: the server's "claimed over 30 days ago" is believable
    let (b, retire, plan) = upload(&e, &status(49, 3.0, Some(vec![3, 4, 5]), Some(vec![1, 2, 3])), now).expect("49 < 50 tops up (the server's own mark is 20)");
    assert!(plan.mint && !plan.rotate_spk);
    assert_eq!(retire, vec![1, 2], "(deleted) an id the server lists as both unclaimed and retired is a contradiction: keep it");
    let up = ids(&b);
    assert_eq!(&up[..3], &[3, 4, 5], "carried first");
    assert_eq!(&up[3..], &(101..=200).collect::<Vec<_>>()[..], "100 new, numbered on from the highest id ever issued");
    assert_eq!(b.signed_prekey.id, 1, "the signed prekey is not rotated");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 1)).unwrap().is_none() && e.with_store(|s| repo::prekey(s.conn(), "otp", 2)).unwrap().is_none(), "retired privates forgotten");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 3)).unwrap().is_some(), "contradictory id kept");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 150)).unwrap().is_some(), "new privates stored before publication");
    // Claimed-but-not-retired privates (6..=100 here) stay: an envelope for them may still be in flight.
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 50)).unwrap().is_some());
}

/// Backdate the creation time of held one-time prekeys.
fn age_otps(e: &Engine, ids: &[u32], days: i64) {
    let at = cl_net::api::now_ms() - days * 86_400_000;
    e.with_store(|s| for id in ids { let p = repo::prekey(s.conn(), "otp", *id).unwrap().unwrap(); repo::put_prekey(s.conn(), "otp", &p, at).unwrap(); });
}

#[test]
fn a_retired_id_is_only_believed_for_a_private_we_minted_over_30_days_ago() {
    // The pure rule (desktop mayRetireOtp): a claim cannot precede the mint.
    let now = 100 * 86_400_000;
    assert!(may_retire_otp(Some(now - 31 * 86_400_000), now), "minted 31 days ago: believable");
    assert!(!may_retire_otp(Some(now - 29 * 86_400_000), now), "minted 29 days ago: the server's claim is impossible");
    assert!(!may_retire_otp(Some(now - SERVER_ENVELOPE_RETENTION_MS), now), "exactly on the boundary: kept");
    assert!(!may_retire_otp(Some(0), now) && !may_retire_otp(None, now), "no creation time on record: refuse");
    assert!(!may_retire_otp(Some(now + 86_400_000), now), "a clock moved backwards keeps more");
    // Engine: a server that retires fresh privates (a device that is back after weeks, a hostile server) deletes nothing it still needs.
    let e = engine(); // holds OTPs 1..=100, all just minted
    let t = cl_net::api::now_ms();
    age_otps(&e, &[7], 31);
    age_otps(&e, &[8], 10);
    let (_, retire, _) = upload(&e, &status(49, 3.0, Some(vec![]), Some(vec![5, 7, 8, 9])), t).unwrap();
    assert_eq!(retire, vec![7], "only the 31-day-old private goes; fresh ones (5, 8, 9) stay although the server named them");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 5)).unwrap().is_some() && e.with_store(|s| repo::prekey(s.conn(), "otp", 8)).unwrap().is_some());
}

#[test]
fn a_status_without_the_id_lists_carries_and_retires_nothing() {
    let e = engine();
    let (b, retire, _) = upload(&e, &status(10, 3.0, None, None), cl_net::api::now_ms()).unwrap();
    assert!(retire.is_empty());
    assert_eq!(ids(&b), (101..=200).collect::<Vec<_>>());
    assert_eq!(otp_count(&e), 200, "nothing was deleted");
}

#[test]
fn a_claimed_id_is_never_carried_and_an_upload_never_exceeds_200() {
    let e = engine();
    // 7 was claimed by someone (absent from `unclaimed`): never re-offered.
    let (b, _, _) = upload(&e, &status(10, 3.0, Some((1..=100).filter(|i| *i != 7).collect()), Some(vec![])), cl_net::api::now_ms()).unwrap();
    assert!(!ids(&b).contains(&7));
    assert!(b.one_time_prekeys.len() <= 200);
    assert!((101..=200).all(|i| ids(&b).contains(&i)), "every fresh key is kept; the oldest carried ones are trimmed");
}

#[test]
fn an_old_signed_prekey_rotates_and_a_healthy_pool_is_not_re_minted() {
    let e = engine();
    let old = cl_net::api::now_ms() - 26 * 24 * 60 * 60 * 1000;
    e.with_store(|s| s.conn().execute("UPDATE prekeys SET created_ms = ?1 WHERE kind = 'spk'", [old]).unwrap());
    let (b, _, plan) = upload(&e, &status(90, 30.0, Some((1..=90).collect()), Some(vec![])), cl_net::api::now_ms()).unwrap();
    assert!(plan.rotate_spk && !plan.mint);
    assert_eq!(b.signed_prekey.id, 2);
    assert_eq!(ids(&b), (1..=90).collect::<Vec<_>>(), "the live prekeys are carried, none minted");
    // The old signed prekey's private is KEPT so an envelope in flight to it still opens.
    assert_eq!(e.with_store(|s| repo::signed_prekeys(s.conn())).unwrap().len(), 2);
}

// ── single flight, failed uploads, hostile status lists, signed-prekey pruning ─────────────────────────

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct KeysNet {
    status_calls: AtomicU32,
    uploads: Mutex<Vec<serde_json::Value>>,
    /// Upload answers 500 while this is > 0 (and counts down).
    fail_uploads: AtomicU32,
    status_body: Mutex<String>,
}

async fn serve_keys(net: Arc<KeysNet>) -> u16 {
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
                let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_owned();
                let (code, out) = if path.starts_with("/v1/keys/status") {
                    net.status_calls.fetch_add(1, Ordering::SeqCst);
                    (200, net.status_body.lock().unwrap().clone())
                } else if path.starts_with("/v1/keys/upload_bundle") {
                    net.uploads.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or_default());
                    if net.fail_uploads.load(Ordering::SeqCst) > 0 { net.fail_uploads.fetch_sub(1, Ordering::SeqCst); (500, "{}".into()) } else { (200, "{}".into()) }
                } else { (200, "{}".into()) };
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).as_bytes()).await;
            });
        }
    });
    port
}

fn engine_on(port: u16) -> Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: None, db_key: [6; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: None,
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("me", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| { repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap(); repo::meta_set(s.conn(), "otp_republish_v1", "1").unwrap(); });
    e.api.set_device_id(Some("my-dev".into()));
    e
}

fn low_status(unclaimed: &[u32]) -> String {
    serde_json::json!({ "otp_remaining": unclaimed.len(), "spk_age_days": 1, "needs_rotation": true, "unclaimed_prekey_ids": unclaimed, "retired_prekey_ids": [] }).to_string()
}

/// Every uploaded one-time prekey public key must be the public half of a private key this device stores under that id.
fn assert_uploaded_pubs_are_stored(e: &Engine, body: &serde_json::Value) {
    for o in body["one_time_prekeys"].as_array().unwrap() {
        let id = o["prekey_id"].as_u64().unwrap() as u32;
        let stored = e.with_store(|s| repo::prekey(s.conn(), "otp", id)).unwrap().unwrap_or_else(|| panic!("uploaded id {id} has no stored private"));
        assert_eq!(stored.pub_b64, o["prekey_pub_b64"].as_str().unwrap(), "id {id}: the published key is not the stored one");
        let derived = cl_crypto::encoding::b64(x25519_dalek::PublicKey::from(&x25519_dalek::StaticSecret::from(*stored.private)).as_bytes());
        assert_eq!(derived, stored.pub_b64, "id {id}: the stored private does not belong to the stored public");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_triggers_run_one_check_and_publish_exactly_what_is_stored() {
    let net = Arc::new(KeysNet::default());
    *net.status_body.lock().unwrap() = low_status(&(1..=10).collect::<Vec<_>>());
    let e = engine_on(serve_keys(net.clone()).await);
    // A page full of signed-prekey-only envelopes used to spawn one unguarded check per envelope.
    let tasks: Vec<_> = (0..12).map(|_| { let e = e.clone(); tokio::spawn(async move { e.maintain_keys(false).await }) }).collect();
    for t in tasks { let _ = t.await.unwrap(); }
    let forced: Vec<_> = (0..6).map(|_| { let e = e.clone(); tokio::spawn(async move { e.maintain_keys(true).await }) }).collect();
    for t in forced { let _ = t.await.unwrap(); }
    let ups = net.uploads.lock().unwrap().clone();
    assert!(!ups.is_empty() && ups.len() <= 2, "single flight: {} uploads", ups.len());
    for u in &ups { assert_uploaded_pubs_are_stored(&e, u); }
    // No id appears twice with different keys across uploads.
    let mut seen = std::collections::HashMap::new();
    for u in &ups { for o in u["one_time_prekeys"].as_array().unwrap() {
        let (id, pubk) = (o["prekey_id"].as_u64().unwrap(), o["prekey_pub_b64"].as_str().unwrap().to_owned());
        assert_eq!(seen.entry(id).or_insert_with(|| pubk.clone()), &pubk, "id {id} was published with two different keys");
    } }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_upload_is_retried_with_the_same_keys_not_new_ones() {
    let net = Arc::new(KeysNet::default());
    *net.status_body.lock().unwrap() = low_status(&(1..=10).collect::<Vec<_>>());
    net.fail_uploads.store(2, Ordering::SeqCst);
    let e = engine_on(serve_keys(net.clone()).await);
    assert!(e.maintain_keys(true).await.is_err());
    assert!(e.maintain_keys(true).await.is_err());
    assert_eq!(otp_count(&e), 200, "the failed attempts stored ONE batch, not one each");
    assert!(e.maintain_keys(true).await.unwrap());
    assert_eq!(otp_count(&e), 200);
    let ups = net.uploads.lock().unwrap().clone();
    assert_eq!(ups.len(), 3);
    assert_eq!(ups[0]["one_time_prekeys"], ups[2]["one_time_prekeys"], "the retry re-offers the same stored keys");
    assert_uploaded_pubs_are_stored(&e, &ups[2]);
    // Now published: the next top-up numbers on past it.
    assert_eq!(e.meta("otp_published_max").unwrap().as_deref(), Some("200"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_rotation_does_not_start_the_25_day_clock_and_reuses_its_signed_prekey() {
    let net = Arc::new(KeysNet::default());
    *net.status_body.lock().unwrap() = serde_json::json!({ "otp_remaining": 90, "spk_age_days": 30, "needs_rotation": true, "unclaimed_prekey_ids": (1..=90).collect::<Vec<u32>>(), "retired_prekey_ids": [] }).to_string();
    net.fail_uploads.store(1, Ordering::SeqCst);
    let e = engine_on(serve_keys(net.clone()).await);
    let old = cl_net::api::now_ms() - 26 * 24 * 60 * 60 * 1000;
    e.with_store(|s| s.conn().execute("UPDATE prekeys SET created_ms = ?1 WHERE kind = 'spk'", [old]).unwrap());
    assert!(e.maintain_keys(true).await.is_err());
    assert_eq!(e.meta("spk_published_ms").unwrap(), None, "no publication, no clock");
    assert!(e.maintain_keys(true).await.unwrap(), "the next attempt retries the rotation");
    let ups = net.uploads.lock().unwrap().clone();
    assert_eq!(ups[0]["signed_prekey_id"], ups[1]["signed_prekey_id"], "the same unpublished signed prekey is re-offered");
    assert_eq!(e.with_store(|s| repo::signed_prekeys(s.conn())).unwrap().len(), 2, "not a third one");
    assert!(e.meta("spk_published_ms").unwrap().is_some());
}

#[test]
fn a_hostile_status_is_bounded_and_does_not_stall() {
    let e = engine();
    let huge: Vec<u32> = (1..=500_000).collect();
    let st = status(10, 3.0, Some(huge.clone()), Some(huge));
    let t = std::time::Instant::now();
    let (b, _, plan) = upload(&e, &st, cl_net::api::now_ms()).unwrap();
    assert!(t.elapsed() < std::time::Duration::from_secs(5), "took {:?}", t.elapsed());
    assert!(plan.unclaimed.len() <= 400 && plan.retired.len() <= 1000, "lists are cut");
    assert!(b.one_time_prekeys.len() <= 200);
}

#[test]
fn local_minting_stops_when_the_server_keeps_claiming_an_empty_pool_we_already_overfill() {
    let e = engine();
    // 700 unconsumed privates already held: a server that says "pool empty" again must not make us mint without bound.
    e.with_store(|s| for id in 101..=700u32 { let (p, pb) = cl_crypto::keys::generate_x25519(); repo::put_prekey(s.conn(), "otp", &repo::StoredPrekey { id, private: p, pub_b64: pb, sig_b64: None }, 1).unwrap(); });
    e.with_store(|s| repo::meta_set(s.conn(), "otp_published_max", "700").unwrap());
    let before = otp_count(&e);
    assert!(upload(&e, &status(0, 3.0, Some(vec![]), Some(vec![])), cl_net::api::now_ms()).is_none());
    assert_eq!(otp_count(&e), before);
}

#[test]
fn otp_ids_stay_monotonic_after_every_prekey_is_consumed() {
    let e = engine(); // holds 1..=100
    e.with_store(|s| for id in 1..=100u32 { repo::delete_prekey(s.conn(), "otp", id).unwrap(); });
    assert_eq!(otp_count(&e), 0);
    e.with_store(|s| repo::meta_set(s.conn(), "otp_published_max", "100").unwrap());
    let (b, _, _) = upload(&e, &status(0, 3.0, Some(vec![]), Some(vec![])), cl_net::api::now_ms()).unwrap();
    assert_eq!(ids(&b), (101..=200).collect::<Vec<_>>(), "never re-issues an id the server may remember");
}

#[test]
fn old_signed_prekeys_are_pruned_35_days_after_they_were_superseded_like_desktop() {
    let e = engine();
    let day = 24 * 60 * 60 * 1000i64;
    let now = 1_800_000_000_000i64;
    // Three signed prekeys: ids 1, 2 superseded, 3 active.
    e.with_store(|s| for id in 2..=3u32 { let (p, pb) = cl_crypto::keys::generate_x25519(); repo::put_prekey(s.conn(), "spk", &repo::StoredPrekey { id, private: p, pub_b64: pb, sig_b64: Some("sig".into()) }, 1).unwrap(); });
    let spks = || e.with_store(|s| repo::signed_prekeys(s.conn())).unwrap().iter().map(|p| p.id).collect::<Vec<_>>();
    assert!(e.prune_superseded_signed_prekeys(now).unwrap().is_empty(), "first sight stamps, never deletes (invariant 2)");
    assert_eq!(spks(), vec![3, 2, 1]);
    assert!(e.prune_superseded_signed_prekeys(now + 34 * day).unwrap().is_empty());
    assert_eq!(e.prune_superseded_signed_prekeys(now + 36 * day).unwrap(), vec![2, 1]);
    assert_eq!(spks(), vec![3], "the active key is never deleted, whatever its age (invariant 1)");
    assert!(e.prune_superseded_signed_prekeys(now + 400 * day).unwrap().is_empty());
    assert_eq!(spks(), vec![3]);
}

#[test]
fn a_clock_that_moved_backwards_restamps_instead_of_deleting() {
    let e = engine();
    e.with_store(|s| { let (p, pb) = cl_crypto::keys::generate_x25519(); repo::put_prekey(s.conn(), "spk", &repo::StoredPrekey { id: 2, private: p, pub_b64: pb, sig_b64: Some("s".into()) }, 1).unwrap(); });
    e.with_store(|s| repo::meta_set(s.conn(), "spk_superseded:1", "9999999999999").unwrap());
    assert!(e.prune_superseded_signed_prekeys(1_800_000_000_000).unwrap().is_empty());
    assert_eq!(e.meta("spk_superseded:1").unwrap().as_deref(), Some("1800000000000"));
}

// ── per-envelope single use inside one page ──────────────────────────────────────────────

#[tokio::test(flavor = "multi_thread")]
async fn two_envelopes_naming_one_prekey_in_one_page_open_only_once() {
    let e = engine();
    // A sender whose device the conversation's list vouches for.
    let key = cl_crypto::keys::generate_ed25519();
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    e.rosters.lock().unwrap().insert("c".into(), (std::time::Instant::now(), vec![cl_net::dto::ConversationDevice {
        device_id: "peer-dev".into(), user_id: "peer".into(), username: Some("peer".into()), avatar_url: None,
        spk_pub_b64: None, spk_id: None, sig_b64: None, identity_pub_b64: Some(pubk.clone()), otp_id: None, otp_pub_b64: None,
    }]));
    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: Some("peer".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap());
    let (spk, otp_pub) = e.with_store(|s| (repo::signed_prekeys(s.conn()).unwrap().remove(0), repo::prekey(s.conn(), "otp", 7).unwrap().unwrap().pub_b64));
    let me = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: Some((7, otp_pub)) };
    let sender = SenderIdentity { signing_key: &key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    let mk = |text: &str, n: &str| cl_net::dto::PulledEnvelope {
        envelope_id: n.into(), conversation_id: "c".into(), envelope_type: "signal_chat".into(),
        ciphertext_b64: envelope::encrypt_for_devices(&serde_json::json!({ "type": "text", "text": text, "client_msg_id": n }).to_string(), &sender, &[me.clone()], None).unwrap().envelope_b64,
        sent_at_client: None, received_at_server: None, franking: None,
    };
    let page = vec![mk("first", "m1"), mk("second", "m2")];
    let mut total = Default::default();
    let mut changed = Default::default();
    let acks = e.process_page(page, &mut total, &mut changed).await.unwrap();
    assert_eq!(acks.len(), 2, "both are settled (acknowledged)");
    let rows = e.with_store(|s| repo::messages(s.conn(), "c", 10)).unwrap();
    let real: Vec<_> = rows.iter().filter(|m| !m.placeholder).collect();
    let phs = rows.iter().filter(|m| m.placeholder).count();
    assert_eq!((real.len(), phs), (1, 1), "the first opens, the second is an undecryptable placeholder, like desktop");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 7)).unwrap().is_none(), "the prekey is gone");
}


// ── lane decrypt-gaps ────────────────────────────────────────────────────────────────────────────

fn page_env(e: &Engine, otp: Option<u32>, text: &str, n: &str, key: &ed25519_dalek::SigningKey) -> cl_net::dto::PulledEnvelope {
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let (spk, otp_pub) = e.with_store(|s| (repo::signed_prekeys(s.conn()).unwrap().remove(0), otp.map(|id| (id, repo::prekey(s.conn(), "otp", id).unwrap().unwrap().pub_b64))));
    let me = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: otp_pub };
    let sender = SenderIdentity { signing_key: key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    cl_net::dto::PulledEnvelope {
        envelope_id: n.into(), conversation_id: "c".into(), envelope_type: "signal_chat".into(),
        ciphertext_b64: envelope::encrypt_for_devices(&serde_json::json!({ "type": "text", "text": text, "client_msg_id": n }).to_string(), &sender, &[me], None).unwrap().envelope_b64,
        sent_at_client: None, received_at_server: None, franking: None,
    }
}

fn recipient_with_sender() -> (Arc<Engine>, ed25519_dalek::SigningKey) {
    let e = engine();
    let key = cl_crypto::keys::generate_ed25519();
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    e.rosters.lock().unwrap().insert("c".into(), (std::time::Instant::now(), vec![cl_net::dto::ConversationDevice {
        device_id: "peer-dev".into(), user_id: "peer".into(), username: Some("peer".into()), avatar_url: None,
        spk_pub_b64: None, spk_id: None, sig_b64: None, identity_pub_b64: Some(pubk), otp_id: None, otp_pub_b64: None,
    }]));
    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: Some("peer".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap());
    (e, key)
}

fn placeholder_details(e: &Engine) -> Vec<String> {
    e.with_store(|s| repo::messages(s.conn(), "c", 50)).unwrap().into_iter().filter(|m| m.placeholder)
        .map(|m| serde_json::from_str::<serde_json::Value>(&m.content_json).unwrap()["detail"].as_str().unwrap_or("-").to_owned()).collect()
}

async fn run_page(e: &Engine, page: Vec<cl_net::dto::PulledEnvelope>) {
    let mut total = Default::default();
    let mut changed = Default::default();
    e.process_page(page, &mut total, &mut changed).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reused_claim_is_reported_as_an_unknown_prekey_exactly_as_desktop_fails_it() {
    // Desktop (real code, oracle/reuse.mjs): the first message consumes the OTP private at once, the second throws
    // WRAP_AUTH_FAILED with "OTP not in local store". Native does the same, and now says why.
    let (e, key) = recipient_with_sender();
    let (a, b) = (page_env(&e, Some(7), "first", "m1", &key), page_env(&e, Some(7), "second", "m2", &key));
    run_page(&e, vec![a]).await;
    run_page(&e, vec![b]).await; // a LATER page: the private is gone
    assert_eq!(placeholder_details(&e), vec!["unknown_otp"]);
    assert_eq!(e.decrypt_failure_counts(), vec![("c".to_string(), "unknown_otp".to_string(), 1)]);
    assert_eq!(e.meta("otp_republish_due").unwrap(), None, "a spent prekey is not a pool problem");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_held_prekey_that_does_not_open_its_envelope_is_a_mismatch_and_asks_for_a_republish() {
    let (e, key) = recipient_with_sender();
    let env = page_env(&e, Some(9), "x", "m1", &key);
    // The server handed the sender a public key that is not the stored one's: swap the stored private.
    e.with_store(|s| { let (p, pb) = cl_crypto::keys::generate_x25519(); repo::put_prekey(s.conn(), "otp", &repo::StoredPrekey { id: 9, private: p, pub_b64: pb, sig_b64: None }, 1).unwrap(); });
    run_page(&e, vec![env]).await;
    assert_eq!(placeholder_details(&e), vec!["otp_mismatch"]);
    assert_eq!(e.meta("otp_republish_due").unwrap().as_deref(), Some("1"));
}

#[tokio::test(flavor = "multi_thread")]
async fn two_envelopes_of_one_page_naming_one_prekey_are_reported_as_in_page_reuse() {
    let (e, key) = recipient_with_sender();
    run_page(&e, vec![page_env(&e, Some(5), "a", "m1", &key), page_env(&e, Some(5), "b", "m2", &key)]).await;
    assert_eq!(placeholder_details(&e), vec!["otp_reused_in_page"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_envelope_without_an_entry_for_this_device_and_an_spk_only_one_we_cannot_open_get_their_own_codes() {
    let (e, key) = recipient_with_sender();
    // No entry: wrapped for someone else.
    let mut other = page_env(&e, None, "x", "m1", &key);
    let stranger = RecipientDevice { device_id: "not-me".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().remove(0).pub_b64), spk_sig_b64: e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().remove(0).sig_b64.unwrap()), otp: None };
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    other.ciphertext_b64 = envelope::encrypt_for_devices("{}", &SenderIdentity { signing_key: &key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") }, &[stranger], None).unwrap().envelope_b64;
    // SPK-only to a signed prekey this device no longer holds.
    let mut gone = page_env(&e, None, "y", "m2", &key);
    let (p, pb) = cl_crypto::keys::generate_x25519();
    let _ = p;
    let id2 = cl_crypto::keys::generate_ed25519();
    let sig = cl_crypto::encoding::b64(&cl_crypto::keys::sign(&id2, &cl_crypto::encoding::from_b64(&pb).unwrap()));
    let lost = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: cl_crypto::encoding::b64(id2.verifying_key().as_bytes()), spk_pub_b64: pb, spk_sig_b64: sig, otp: None };
    gone.ciphertext_b64 = envelope::encrypt_for_devices("{}", &SenderIdentity { signing_key: &key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") }, &[lost], None).unwrap().envelope_b64;
    run_page(&e, vec![other, gone]).await;
    let mut d = placeholder_details(&e);
    d.sort();
    assert_eq!(d, vec!["no_entry", "wrap_failed"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_republish_puts_the_stored_public_keys_on_the_server_once_and_again_when_a_mismatch_was_seen() {
    let net = Arc::new(KeysNet::default());
    *net.status_body.lock().unwrap() = serde_json::json!({ "otp_remaining": 100, "spk_age_days": 1, "needs_rotation": false, "unclaimed_prekey_ids": (1..=100).collect::<Vec<u32>>(), "retired_prekey_ids": [] }).to_string();
    let e = engine_on(serve_keys(net.clone()).await);
    e.with_store(|s| s.conn().execute("DELETE FROM meta WHERE key = 'otp_republish_v1'", []).unwrap());
    assert!(e.maintain_keys(true).await.unwrap(), "first run of this version republishes although the pool is healthy");
    let ups = net.uploads.lock().unwrap().clone();
    assert_eq!(ups.len(), 1);
    assert_eq!(ups[0]["one_time_prekeys"].as_array().unwrap().len(), 100, "every unclaimed prekey we hold, none minted");
    assert_uploaded_pubs_are_stored(&e, &ups[0]);
    assert_eq!(otp_count(&e), 100, "nothing was minted");
    assert!(!e.maintain_keys(true).await.unwrap(), "healthy and already republished: nothing to do");
    e.with_store(|s| repo::meta_set(s.conn(), "otp_republish_due", "1").unwrap());
    assert!(e.maintain_keys(true).await.unwrap(), "a mismatch seen on an inbound envelope asks again");
    assert_eq!(e.meta("otp_republish_due").unwrap().as_deref(), Some("0"));
}

/// A conversation row plus a helper that inserts placeholder / real rows with a given reason and time.
fn heal_fixture(e: &Engine) {
    e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: Some("peer".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap());
}

fn put_row(c: &cl_store::rusqlite::Connection, id: &str, placeholder: bool, reason: &str, at: &str) {
    let content = if placeholder { serde_json::json!({ "type": "placeholder", "reason": reason }).to_string() } else { serde_json::json!({ "type": "text", "text": id }).to_string() };
    repo::insert_message(c, &repo::Message { id: id.into(), conversation_id: "c".into(), author_user_id: None, author_device_id: None, kind: if placeholder { "placeholder".into() } else { "text".into() }, content_json: content, body_text: None, sent_at: at.into(), order_at: at.into(), status: "received".into(), edited_at: None, deleted: false, placeholder, saved: false, reply_to_id: None }).unwrap();
}

fn ms(iso: &str) -> i64 { cl_crypto::time::parse_iso_ms(iso).unwrap() }

#[test]
fn a_placeholder_is_healed_by_the_real_message_that_arrives_by_history_transfer() {
    let e = engine();
    heal_fixture(&e);
    e.with_store(|s| {
        let c = s.conn();
        put_row(c, "ph:e1", true, "undecryptable", "2026-11-02T10:00:00.400Z");
        put_row(c, "ph:e2", true, "undecryptable", "2026-11-02T10:05:00.000Z");
        let at = ms("2026-11-02T10:00:01.000Z");
        assert_eq!(repo::heal_placeholder_near(c, "c", at, 3_000, "imported").unwrap(), repo::Heal::Healed("ph:e1".into()), "0.6 s away: the same message");
        assert_eq!(repo::heal_placeholder_near(c, "c", at, 3_000, "imported").unwrap(), repo::Heal::NoCandidate, "the other one is 5 minutes away: kept");
        assert!(repo::message(c, "ph:e1").unwrap().is_none() && repo::message(c, "ph:e2").unwrap().is_some());
        assert_eq!(repo::meta_get(c, repo::HEALED_COUNT_KEY).unwrap().as_deref(), Some("1"), "the heal is recorded");
    });
}

#[test]
fn only_undecryptable_and_malformed_placeholders_heal_never_unverified_or_invalid() {
    // D2: `unverified` = the sender claim was rejected (impersonation signal), `invalid` = the content failed validation.
    let e = engine();
    heal_fixture(&e);
    e.with_store(|s| {
        let c = s.conn();
        put_row(c, "ph:unv", true, "unverified", "2026-11-02T10:00:00.000Z");
        put_row(c, "ph:inv", true, "invalid", "2026-11-02T10:00:00.500Z");
        let at = ms("2026-11-02T10:00:00.200Z");
        assert_eq!(repo::heal_placeholder_near(c, "c", at, 3_000, "imported").unwrap(), repo::Heal::NoCandidate);
        assert!(repo::message(c, "ph:unv").unwrap().is_some() && repo::message(c, "ph:inv").unwrap().is_some());
        put_row(c, "ph:mal", true, "malformed", "2026-11-02T10:00:02.000Z");
        assert_eq!(repo::heal_placeholder_near(c, "c", at, 3_000, "imported").unwrap(), repo::Heal::Healed("ph:mal".into()), "a malformed one further away still heals, the closer unverified/invalid ones do not shadow it");
        assert!(repo::message(c, "ph:unv").unwrap().is_some() && repo::message(c, "ph:inv").unwrap().is_some());
    });
}

#[test]
fn nothing_heals_while_another_real_message_sits_in_the_window() {
    // D3: the imported row may be a duplicate of that readable message, and the nearby placeholder a different message.
    let e = engine();
    heal_fixture(&e);
    e.with_store(|s| {
        let c = s.conn();
        put_row(c, "real-1", false, "", "2026-11-02T10:00:00.000Z");
        put_row(c, "ph:e2", true, "undecryptable", "2026-11-02T10:00:01.000Z");
        put_row(c, "imported", false, "", "2026-11-02T10:00:00.500Z");
        let at = ms("2026-11-02T10:00:00.500Z");
        assert_eq!(repo::heal_placeholder_near(c, "c", at, 3_000, "imported").unwrap(), repo::Heal::Occupied);
        assert!(repo::message(c, "ph:e2").unwrap().is_some(), "the placeholder of the message that never arrived is kept");
        assert_eq!(repo::meta_get(c, repo::HEALED_COUNT_KEY).unwrap(), None, "nothing was healed, nothing is counted");
        // The imported row alone (excluded by id) does not occupy its own window; a real row OUTSIDE the window does not either.
        c.execute("DELETE FROM messages WHERE id = 'real-1'", []).unwrap();
        put_row(c, "real-far", false, "", "2026-11-02T10:10:00.000Z");
        assert_eq!(repo::heal_placeholder_near(c, "c", at, 3_000, "imported").unwrap(), repo::Heal::Healed("ph:e2".into()));
    });
}

#[test]
fn healing_does_not_scan_the_conversation_and_stays_fast_at_scale() {
    // D1: every imported row used to read ALL the conversation's placeholders. 40k rows, 4k placeholders, 4k heals. The plan
    // assertion is the deterministic guard; the (generous, load-tolerant) time bound catches a regression to a scan on top.
    let e = engine();
    heal_fixture(&e);
    let base = ms("2026-01-01T00:00:00.000Z");
    e.with_store(|s| {
        let c = s.conn();
        c.execute_batch("BEGIN").unwrap();
        let mut ins = c.prepare("INSERT INTO messages (id, conversation_id, kind, content_json, sent_at, order_at, status, placeholder) VALUES (?1, 'c', ?2, ?3, ?4, ?4, 'received', ?5)").unwrap();
        for i in 0..40_000i64 {
            let at = cl_crypto::time::to_iso(base + i * 60_000); // one a minute: no neighbours within 3 s
            if i % 10 == 0 { ins.execute(cl_store::rusqlite::params![format!("ph:{i}"), "placeholder", r#"{"type":"placeholder","reason":"undecryptable"}"#, at, 1]).unwrap(); }
            else if i % 10 == 5 { ins.execute(cl_store::rusqlite::params![format!("m{i}"), "text", r#"{"type":"text","text":"x"}"#, at, 0]).unwrap(); }
        }
        drop(ins);
        c.execute_batch("COMMIT").unwrap();
        // Both lookups must be range scans on an index, never a scan of the conversation.
        let plans = repo::heal_query_plans(c).unwrap();
        assert!(plans[0].contains("SEARCH") && plans[0].contains("messages_by_conversation") && plans[0].contains("order_at>"), "real-row lookup: {}", plans[0]);
        assert!(plans[1].contains("SEARCH") && plans[1].contains("messages_placeholders") && plans[1].contains("order_at>"), "placeholder lookup: {}", plans[1]);
        assert!(!plans.iter().any(|p| p.contains("SCAN")), "{plans:?}");
        let t = std::time::Instant::now();
        let mut healed = 0;
        for i in (0..40_000i64).step_by(10) {
            if let repo::Heal::Healed(_) = repo::heal_placeholder_near(c, "c", base + i * 60_000 + 500, 3_000, "imported").unwrap() { healed += 1; }
        }
        let took = t.elapsed();
        assert_eq!(healed, 4_000, "every placeholder healed exactly once");
        assert!(took < std::time::Duration::from_secs(60), "4000 heals over 40k rows took {took:?}");
    });
}

#[test]
fn an_unfilled_status_republish_mints_nothing_and_does_not_replace_the_pool() {
    // C1: a status without the id lists (older server / hostile one) has nothing to re-offer. The old `carried.is_empty()`
    // branch minted 100 new keys and replaced the whole server pool.
    let e = engine();
    e.with_store(|s| repo::meta_set(s.conn(), "otp_republish_due", "1").unwrap());
    let before = e.with_store(|s| repo::otp_ids(s.conn())).unwrap();
    for st in [status(100, 3.0, None, None), status(100, 3.0, Some(vec![]), Some(vec![]))] {
        let plan = e.plan_key_upload(&st, cl_net::api::now_ms()).unwrap().expect("a republish is due");
        assert!(plan.republish && !plan.mint);
        let id = e.identity().unwrap();
        assert!(e.prepare_upload(&id, 1, &plan, cl_net::api::now_ms()).unwrap().is_none(), "nothing to upload: the pool is left alone");
        assert_eq!(e.with_store(|s| repo::otp_ids(s.conn())).unwrap(), before, "no key was minted");
        assert_eq!(e.meta("otp_republish_due").unwrap().as_deref(), Some("0"), "settled, so it does not retry every minute");
        e.with_store(|s| repo::meta_set(s.conn(), "otp_republish_due", "1").unwrap());
    }
    // A low pool still mints (that is the one legitimate reason).
    let plan = e.plan_key_upload(&status(10, 3.0, None, None), cl_net::api::now_ms()).unwrap().unwrap();
    let id = e.identity().unwrap();
    assert!(e.prepare_upload(&id, 1, &plan, cl_net::api::now_ms()).unwrap().is_some());
    assert!(e.with_store(|s| repo::otp_ids(s.conn())).unwrap().len() > before.len());
}

#[test]
fn a_forged_mismatch_asks_for_a_republish_at_most_once_per_cool_down_and_a_newer_one_survives_an_in_flight_upload() {
    // C2.
    let e = engine();
    let now = cl_net::api::now_ms();
    e.with_store(|s| {
        let c = s.conn();
        // The race: a mismatch lands AFTER the plan read the sequence; the finished republish must not swallow it.
        repo::meta_set(c, "otp_republish_due", "1").unwrap();
    });
    let plan = e.plan_key_upload(&status(100, 3.0, Some((1..=100).collect()), Some(vec![])), now).unwrap().expect("due");
    e.with_store(|s| s.conn().execute("INSERT OR REPLACE INTO meta (key, value) VALUES ('otp_mismatch_seq', '1')", []).unwrap());
    let id = e.identity().unwrap();
    let prepared = e.prepare_upload(&id, 1, &plan, now).unwrap().unwrap();
    e.mark_published(&prepared, now).unwrap();
    assert_eq!(e.meta("otp_republish_due").unwrap().as_deref(), Some("1"), "a mismatch that arrived mid-flight is still owed a repair");
    // Cool-down: a republish just landed, so a flood of forged mismatches does not raise the flag again.
    e.with_store(|s| repo::meta_set(s.conn(), "otp_republish_due", "0").unwrap());
    for _ in 0..50 { e.note_decrypt_failure("c", "otp_mismatch"); }
    assert_eq!(e.meta("otp_republish_due").unwrap().as_deref(), Some("0"), "inside the cool-down the flag stays down");
    assert_eq!(e.decrypt_failure_counts()[0].2, 50, "but every one is still counted");
    // After the cool-down it is honoured again.
    e.with_store(|s| repo::meta_set(s.conn(), "otp_republish_last_ms", &(cl_net::api::now_ms() - 7 * 3_600_000).to_string()).unwrap());
    e.note_decrypt_failure("c", "otp_mismatch");
    assert_eq!(e.meta("otp_republish_due").unwrap().as_deref(), Some("1"));
}

#[test]
fn the_last_install_reason_shows_for_a_real_uuid_channel_and_the_report_copy_has_no_ids() {
    // M1: the old lookup string-matched the id-scrubbed delivery log with the raw id, so it never matched a UUID.
    let e = engine();
    let (chan, server) = ("3b81b51b-6ea0-43e6-9873-0b310ae4db1a", "9f2c1d4e-0a1b-4c3d-8e5f-7a6b5c4d3e2f");
    {
        let p = e.pacing();
        let mut g = p.lock().unwrap();
        g.reask.targets.add(server, chan, 4);
        g.asks.note_install_failure_why(chan, 4, crate::key_pacing::install_failure_code("[E2EE:KEY_DISTRIBUTOR_REJECTED] unattributed"), cl_net::api::now_ms());
    }
    let lines = e.key_diagnostics_lines();
    let line = lines.iter().find(|l| l.starts_with("channel ")).expect("a channel line");
    assert!(line.contains(chan) && line.contains("failed installs 1") && line.contains("last install: #4 distributor_rejected"), "{line}");
    // The emitted Diagnostic event text is scrubbed in the log, which is why the log can not be the source.
    let scrubbed = crate::diagnostics::scrub_text(&format!("channel key {chan}#4: whatever"));
    assert!(!scrubbed.contains(chan));
    // Copy / report text: ids replaced, the rest intact.
    let copy = e.key_diagnostics_scrubbed().join("\n");
    assert!(!copy.contains(chan) && !copy.contains(server), "{copy}");
    assert!(copy.contains("last install: #4 distributor_rejected") && copy.contains("<id>"), "{copy}");
    // A key that installs clears the reason.
    e.asks().note_installed(chan, 4);
    assert!(!e.key_diagnostics_lines().join("\n").contains("last install"));
}

#[test]
fn install_failure_codes_are_a_fixed_set_and_carry_none_of_the_detail() {
    use crate::key_pacing::install_failure_code as code;
    assert_eq!(code("[E2EE:KEY_MALFORMED] key is not 32 bytes"), "key_malformed");
    assert_eq!(code("[E2EE:EPOCH_IMPLAUSIBLE] epoch 9 is ahead of the registry (None)"), "epoch_implausible");
    assert_eq!(code("[E2EE:DECRYPT] wrap failed"), "decrypt");
    assert_eq!(code("some db error 3b81b51b-6ea0-43e6-9873-0b310ae4db1a"), "other");
    assert_eq!(code("[E2EE:SOMETHING_NEW] x"), "other");
}

#[test]
fn an_unpublished_newer_signed_prekey_is_never_pruned_and_never_makes_the_published_one_look_superseded() {
    let e = engine();
    let day = 24 * 60 * 60 * 1000i64;
    e.with_store(|s| { let (p, pb) = cl_crypto::keys::generate_x25519(); repo::put_prekey(s.conn(), "spk", &repo::StoredPrekey { id: 2, private: p, pub_b64: pb, sig_b64: Some("s".into()) }, 1).unwrap(); repo::meta_set(s.conn(), "spk_published_id", "1").unwrap(); });
    assert!(e.prune_superseded_signed_prekeys(1_800_000_000_000).unwrap().is_empty());
    assert!(e.prune_superseded_signed_prekeys(1_800_000_000_000 + 400 * day).unwrap().is_empty(), "id 1 is what the server serves; id 2 is waiting to be published");
    assert_eq!(e.with_store(|s| repo::signed_prekeys(s.conn())).unwrap().len(), 2);
}

// ── lane sec-fix-core ────────────────────────────────────────────────────────────────────────────

fn page_env_content(e: &Engine, content: serde_json::Value, n: &str, key: &ed25519_dalek::SigningKey) -> cl_net::dto::PulledEnvelope {
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let spk = e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().remove(0));
    let me = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: None };
    let sender = SenderIdentity { signing_key: key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    cl_net::dto::PulledEnvelope {
        envelope_id: n.into(), conversation_id: "c".into(), envelope_type: "signal_chat".into(),
        ciphertext_b64: envelope::encrypt_for_devices(&content.to_string(), &sender, &[me], None).unwrap().envelope_b64,
        sent_at_client: None, received_at_server: None, franking: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_cannot_author_a_system_row_even_one_that_looks_like_a_ban() {
    // M1: the row would render as an authorless app-chrome pill.
    let (e, key) = recipient_with_sender();
    let forged = serde_json::json!({ "type": "system", "kind": "member_event", "event": "member_ban", "subject_user_id": "victim", "actor_user_id": "moderator", "client_msg_id": "sys1" });
    let plain = serde_json::json!({ "type": "system", "text": "Your safety number with Bob changed. Re-verify at evil.example", "client_msg_id": "sys2" });
    run_page(&e, vec![page_env_content(&e, forged, "e1", &key), page_env_content(&e, plain, "e2", &key)]).await;
    let rows = e.with_store(|s| repo::messages(s.conn(), "c", 50)).unwrap();
    assert!(rows.iter().all(|m| m.kind != "system"), "no peer-authored system row: {:?}", rows.iter().map(|m| (&m.id, &m.kind)).collect::<Vec<_>>());
    assert_eq!(rows.iter().filter(|m| m.placeholder).count(), 2, "shown as couldn't-show placeholders instead");
    // a normal attributed card from the same peer is still accepted
    run_page(&e, vec![page_env_content(&e, serde_json::json!({ "type": "call_event", "call_id": "k1", "event": "started", "client_msg_id": "ce1" }), "e3", &key)]).await;
    assert!(e.with_store(|s| repo::message(s.conn(), "ce1")).unwrap().is_some_and(|m| m.author_user_id.as_deref() == Some("peer")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_sender_chosen_id_cannot_reach_another_conversations_row_or_the_placeholder_namespace() {
    // L2.
    let (e, key) = recipient_with_sender();
    e.with_store(|s| {
        let c = s.conn();
        repo::upsert_conversation(c, &repo::Conversation { id: "other".into(), kind: "dm".into(), title: None, other_user_id: Some("x".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap();
        repo::insert_message(c, &repo::Message { id: "victim-msg".into(), conversation_id: "other".into(), author_user_id: Some("x".into()), author_device_id: None, kind: "text".into(), content_json: "{}".into(), body_text: Some("mine".into()), sent_at: "2026-01-01T00:00:00Z".into(), order_at: "2026-01-01T00:00:00Z".into(), status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None }).unwrap();
        repo::set_franking(c, "victim-msg", Some("{\"evidence\":\"original\"}")).unwrap();
    });
    let evil = serde_json::json!({ "type": "attachment", "client_msg_id": "victim-msg", "attachment_id": "att-evil", "mime": "image/png", "byte_size": 12, "file_key_b64": "k", "file_nonce_b64": "n", "filename": "a.png" });
    let ph = serde_json::json!({ "type": "text", "text": "x", "client_msg_id": "ph:whatever" });
    run_page(&e, vec![page_env_content(&e, evil, "e1", &key), page_env_content(&e, ph, "e2", &key)]).await;
    e.with_store(|s| {
        let c = s.conn();
        assert_eq!(repo::franking(c, "victim-msg").unwrap().as_deref(), Some("{\"evidence\":\"original\"}"), "franking evidence untouched");
        assert!(repo::media(c, "att-evil").unwrap().is_none(), "no media row owned by a no-op insert");
        let victim = repo::message(c, "victim-msg").unwrap().unwrap();
        assert_eq!((victim.conversation_id.as_str(), victim.body_text.as_deref()), ("other", Some("mine")));
        let ids: Vec<String> = repo::messages(c, "c", 50).unwrap().into_iter().map(|m| m.id).collect();
        assert!(ids.contains(&"e2".to_string()) && !ids.contains(&"ph:whatever".to_string()), "a reserved id falls back to the envelope id: {ids:?}");
    });
}

#[test]
fn an_otp_whose_stored_public_does_not_match_its_private_is_repaired_before_upload() {
    // C3.
    let e = engine();
    let now = cl_net::api::now_ms();
    e.with_store(|s| { let (_, other_pub) = cl_crypto::keys::generate_x25519(); let mut p = repo::prekey(s.conn(), "otp", 7).unwrap().unwrap(); p.pub_b64 = other_pub; repo::put_prekey(s.conn(), "otp", &p, 1).unwrap(); });
    e.with_store(|s| repo::meta_set(s.conn(), "otp_republish_due", "1").unwrap());
    let (b, _, _) = upload(&e, &status(100, 3.0, Some((1..=100).collect()), Some(vec![])), now).expect("a republish is due");
    let up = b.one_time_prekeys.iter().find(|o| o.id == 7).expect("id 7 is re-offered");
    let stored = e.with_store(|s| repo::prekey(s.conn(), "otp", 7)).unwrap().unwrap();
    assert_eq!(up.pub_b64, cl_crypto::keys::x25519_public_b64(&stored.private), "the uploaded public is derived from the private");
    assert_eq!(stored.pub_b64, up.pub_b64, "and the row was repaired");
}

#[test]
fn the_failure_counter_evicts_the_least_recently_updated_ignores_oversized_ids_and_forgets_a_deleted_chat() {
    // F3.
    let e = engine();
    for i in 0..201 { e.note_decrypt_failure(&format!("c{i:03}"), "no_entry"); }
    e.note_decrypt_failure("c000", "no_entry"); // c000 was evicted (it was the oldest); it comes back as the newest
    let ids: Vec<String> = e.decrypt_failure_counts().into_iter().map(|(c, _, _)| c).collect();
    assert!(ids.contains(&"c200".to_string()) && ids.contains(&"c000".to_string()), "the newest are kept");
    assert!(!ids.contains(&"c001".to_string()), "the least recently updated went, not the smallest id");
    assert_eq!(ids.len(), 200);
    e.note_decrypt_failure(&"z".repeat(500), "no_entry");
    assert_eq!(e.decrypt_failure_counts().len(), 200, "an oversized id is not counted");
    e.forget_conversation_local("c200");
    assert!(!e.decrypt_failure_counts().iter().any(|(c, _, _)| c == "c200"), "counters go with the conversation");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_junk_envelope_copying_an_ephemeral_key_cannot_mark_the_real_one_as_a_replay_and_an_opened_one_burns_its_prekey() {
    // L1 (channel-key pull).
    let log = std::sync::Arc::new(Mutex::new(vec![]));
    let e0 = engine();
    let real = envelope_to(&e0, Some(7));
    // Junk: the real envelope's header (same eph) with a corrupted ciphertext.
    let mut v: serde_json::Value = serde_json::from_slice(&cl_crypto::encoding::from_b64(&real).unwrap()).unwrap();
    v["ct"] = serde_json::Value::String(cl_crypto::encoding::b64(&[7u8; 48]));
    let junk = cl_crypto::encoding::b64(&serde_json::to_vec(&v).unwrap());
    let pending = std::sync::Arc::new(Mutex::new(junk.clone()));
    let p2 = pending.clone();
    let port = crate::key_pacing::tests::serve(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("channel-keys/pending") => (200, serde_json::json!([{ "envelope_id": "env1", "channel_id": "ch1", "epoch": 1, "ciphertext_b64": p2.lock().unwrap().clone() }]).to_string()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    e.with_store(|s| { let p = repo::prekey(e0.store.lock().unwrap().conn(), "otp", 7).unwrap().unwrap(); repo::put_prekey(s.conn(), "otp", &p, 1).unwrap(); let sp = repo::signed_prekeys(e0.store.lock().unwrap().conn()).unwrap().remove(0); repo::put_prekey(s.conn(), "spk", &sp, 1).unwrap(); });
    let eph = cl_crypto::envelope::peek_eph_key(&real).unwrap();
    let _ = e.pull_channel_keys("s1").await;
    assert!(!e.with_store(|s| repo::eph_seen(s.conn(), &eph)).unwrap(), "an envelope that did not authenticate spends nothing");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 7)).unwrap().is_some());
    // Now the REAL one: it opens (so it is authentic) though its sender is not a listed member and nothing is installed.
    *pending.lock().unwrap() = real.clone();
    let _ = e.pull_channel_keys("s1").await;
    assert!(e.with_store(|s| repo::eph_seen(s.conn(), &eph)).unwrap(), "an authenticated envelope is spent");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 7)).unwrap().is_none(), "and the one-time prekey it used is burned");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_key_envelope_whose_distributor_check_could_not_be_answered_stays_on_the_server_unspent_and_is_pulled_again() {
    // missed-on-reconnect: the first seconds after a link returns, the distributor lookup fails (offline / 5xx / 429). That used to be
    // read as "not a member": the envelope was rejected, its one-time prekey burned, and it was ACKED, so the server deleted the only
    // copy of a key the phone could not otherwise get while no other holder was online.
    let log = std::sync::Arc::new(Mutex::new(vec![]));
    let e0 = engine();
    let real = envelope_to(&e0, Some(7));
    let down = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let d2 = down.clone();
    let real2 = real.clone();
    let port = crate::key_pacing::tests::serve(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("channel-keys/pending") => (200, serde_json::json!([{ "envelope_id": "env1", "channel_id": "ch1", "epoch": 1, "ciphertext_b64": real2 }]).to_string()),
        ("GET", x) if x.contains("/members/") && d2.load(std::sync::atomic::Ordering::Relaxed) => (503, "{}".into()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    e.with_store(|s| { let p = repo::prekey(e0.store.lock().unwrap().conn(), "otp", 7).unwrap().unwrap(); repo::put_prekey(s.conn(), "otp", &p, 1).unwrap(); let sp = repo::signed_prekeys(e0.store.lock().unwrap().conn()).unwrap().remove(0); repo::put_prekey(s.conn(), "spk", &sp, 1).unwrap(); });
    let eph = cl_crypto::envelope::peek_eph_key(&real).unwrap();
    let acks = |log: &Mutex<Vec<String>>| log.lock().unwrap().iter().filter(|l| l.contains("channel-keys/ack")).count();

    let out = e.pull_channel_keys("s1").await.unwrap();
    assert_eq!((out.deferred, out.rejected, out.acked), (1, 0, 0), "{out:?}");
    assert_eq!(acks(&log), 0, "an unanswered check is never acknowledged (the server would delete the envelope)");
    assert!(!e.with_store(|s| repo::eph_seen(s.conn(), &eph)).unwrap(), "and spends nothing");
    assert!(e.with_store(|s| repo::prekey(s.conn(), "otp", 7)).unwrap().is_some(), "the one-time prekey is kept for the next pull");

    // The link works again: the follow-up pull (scheduled by the first, compressed in tests) reaches a real verdict.
    down.store(false, std::sync::atomic::Ordering::Relaxed);
    for _ in 0..100 {
        if acks(&log) > 0 { break; }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(acks(&log), 1, "the scheduled follow-up pull opened it again and settled it: {:?}", log.lock().unwrap());
    assert!(e.with_store(|s| repo::eph_seen(s.conn(), &eph)).unwrap(), "now judged, so spent");
}

// ── security-1 F-01: a sender cannot plant a local-only `_` field (a file path this device would later delete) ─────────────

#[tokio::test(flavor = "multi_thread")]
async fn a_peer_cannot_plant_a_local_path_in_a_received_attachment_and_so_cannot_make_us_delete_a_file() {
    let (e, key) = recipient_with_sender();
    let victim = std::env::temp_dir().join(format!("cl-sec1-victim-{}", std::process::id()));
    std::fs::write(&victim, b"precious").unwrap();
    let mut env = page_env(&e, None, "x", "m1", &key);
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let (spk, _) = e.with_store(|s| (repo::signed_prekeys(s.conn()).unwrap().remove(0), ()));
    let me = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: None };
    let sender = SenderIdentity { signing_key: &key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    let content = serde_json::json!({
        "type": "attachment", "client_msg_id": "m1", "attachment_id": "att-1", "filename": "a.png", "byte_size": 3, "mime": "image/png",
        "file_key_b64": cl_crypto::encoding::b64(&[1u8; 32]), "file_nonce_b64": cl_crypto::encoding::b64(&[2u8; 12]), "_local_path": victim.to_str().unwrap(),
    });
    env.ciphertext_b64 = envelope::encrypt_for_devices(&content.to_string(), &sender, &[me], None).unwrap().envelope_b64;
    run_page(&e, vec![env]).await;
    let row = e.with_store(|s| repo::message(s.conn(), "m1")).unwrap().expect("the attachment message is stored");
    assert!(!row.content_json.contains("_local_path"), "the sender-chosen local-only field is dropped before storing: {}", row.content_json);
    e.drop_media_files("m1", &row.content_json);
    assert!(victim.exists(), "deleting the message's files never touches a path the sender named");
    // Defence in depth: even stored content that DOES carry the field only reaches the app's own staging directory.
    e.drop_media_files("m1", &serde_json::json!({ "_local_path": victim.to_str().unwrap() }).to_string());
    assert!(victim.exists());
    let _ = std::fs::remove_file(&victim);
}

#[test]
fn only_the_app_staging_directory_is_deletable_through_a_local_path() {
    use crate::media::is_outgoing_staging_path as ok;
    assert!(ok("/data/user/0/chat.cipherline.app/files/media/outgoing/3f2a"));
    assert!(ok("/var/mobile/Containers/Data/Application/X/Library/Application Support/media/outgoing/3f2a"));
    assert!(!ok("/data/user/0/chat.cipherline.app/files/core.db"));
    assert!(!ok("/data/user/0/chat.cipherline.app/files/media/outgoing/../../core.db"));
    assert!(!ok("media/outgoing/x"), "relative paths are never ours");
    assert!(!ok("/media/outgoing"), "the directory itself is not a staged file");
    assert!(!ok("/data/x/media/other/f"));
}

// ── channel-blank: a fresh sign-in pulling many key envelopes asks the server once per distributor, not once per envelope ──────

/// A `channel_key` envelope for `channel`#`epoch` from the distributor `peer`/`peer-dev` signing with `key`, to `e`'s device.
fn key_envelope_from(e: &Engine, key: &ed25519_dalek::SigningKey, channel: &str, epoch: i64) -> String {
    let spk = e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().into_iter().next().unwrap());
    let me = RecipientDevice { device_id: "my-dev".into(), identity_pub_b64: e.identity_pub_b64().unwrap(), spk_pub_b64: spk.pub_b64, spk_sig_b64: spk.sig_b64.unwrap(), otp: None };
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let sender = SenderIdentity { signing_key: key, identity_pub_b64: &pubk, user_id: "peer", device_id: Some("peer-dev") };
    let content = serde_json::json!({ "type": "channel_key", "channel_id": channel, "epoch": epoch, "key_b64": cl_crypto::encoding::b64(&[epoch as u8; 32]) });
    envelope::encrypt_for_devices(&content.to_string(), &sender, &[me], None).unwrap().envelope_b64
}

fn many_key_envelopes(e: &Engine, key: &ed25519_dalek::SigningKey) -> serde_json::Value {
    let mut list = vec![];
    for c in 0..6 { for ep in 1..=5 { list.push(serde_json::json!({ "envelope_id": format!("env-{c}-{ep}"), "channel_id": format!("ch{c}"), "epoch": ep, "ciphertext_b64": key_envelope_from(e, key, &format!("ch{c}"), ep) })); } }
    serde_json::Value::Array(list)
}

#[tokio::test(flavor = "multi_thread")]
async fn thirty_key_envelopes_from_one_distributor_cost_one_device_lookup_and_all_install() {
    let log = std::sync::Arc::new(Mutex::new(vec![]));
    let key = cl_crypto::keys::generate_ed25519();
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let pending = std::sync::Arc::new(Mutex::new(String::from("[]")));
    let p2 = pending.clone();
    let port = crate::key_pacing::tests::serve(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("channel-keys/pending") => (200, p2.lock().unwrap().clone()),
        ("GET", x) if x.contains("/members/peer/devices") => (200, serde_json::json!([{ "device_id": "peer-dev", "identity_pub_b64": pubk }]).to_string()),
        ("GET", x) if x.contains("/viewers") => (200, r#"{"all":true}"#.into()),
        ("GET", x) if x.contains("/epoch") => (200, r#"{"epoch":5}"#.into()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    *pending.lock().unwrap() = many_key_envelopes(&e, &key).to_string();
    let out = e.pull_channel_keys("s1").await.unwrap();
    assert_eq!((out.installed, out.deferred, out.rejected), (30, 0, 0), "{out:?}");
    let count = |pat: &str| log.lock().unwrap().iter().filter(|l| l.contains(pat)).count();
    assert_eq!(count("/members/peer/devices"), 1, "one device list per distributor per pull, not one per envelope");
    assert!(count("/viewers") <= 6, "at most one viewer list per channel: {}", count("/viewers"));
    assert!(count("/epoch") <= 6, "at most one registry read per channel: {}", count("/epoch"));
    for c in 0..6 { assert_eq!(e.held_epochs(&format!("ch{c}")).len(), 5); }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_rate_limited_distributor_lookup_stops_the_pull_instead_of_hammering_the_server_once_per_envelope() {
    // The owner's report: twenty "[E2EE:UNANSWERED] distributor lookup" lines a second, one refused lookup per envelope.
    let log = std::sync::Arc::new(Mutex::new(vec![]));
    let key = cl_crypto::keys::generate_ed25519();
    let pending = std::sync::Arc::new(Mutex::new(String::from("[]")));
    let p2 = pending.clone();
    let port = crate::key_pacing::tests::serve(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("channel-keys/pending") => (200, p2.lock().unwrap().clone()),
        ("GET", x) if x.contains("/members/") => (503, "{}".into()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    *pending.lock().unwrap() = many_key_envelopes(&e, &key).to_string();
    let out = e.pull_channel_keys("s1").await.unwrap();
    assert_eq!((out.installed, out.deferred, out.rejected, out.acked), (0, 30, 0, 0), "{out:?}");
    let lookups = log.lock().unwrap().iter().filter(|l| l.contains("/members/")).count();
    // 1 for this pull (the scheduled follow-up pull, 40 ms later in tests, may have added one more by now); it was one per envelope (30).
    assert!(lookups <= 2, "one unanswered lookup ends the pull's lookups (it was one per envelope): {lookups}");
}

// ── phone-battery-keys: the `viewers` pattern of the owner's log, pull side ────────────────────────────────────────────

/// The log: `channel key <id>#1/#2/#20..: kept on the server, will retry ([E2EE:UNANSWERED] viewers)` for the SAME few keys every 0.5-1.2 s
/// for 7 s. A pull is triggered by a reconnect, `server:channel_key_envelopes_ready`, the re-ask ladder, a channel open, the foreground
/// sweep and the follow-up chain. channel-blank made one pull stop at its first refusal; the next trigger still asked again.
#[tokio::test(flavor = "multi_thread")]
async fn eight_pulls_while_viewers_answers_429_cost_one_lookup_one_listing_and_one_log_line() {
    let log = std::sync::Arc::new(Mutex::new(vec![]));
    let key = cl_crypto::keys::generate_ed25519();
    let pubk = cl_crypto::encoding::b64(key.verifying_key().as_bytes());
    let pending = std::sync::Arc::new(Mutex::new(String::from("[]")));
    let p2 = pending.clone();
    let port = crate::phone_battery_tests::serve_ra(log.clone(), move |m, p, _| match (m, p) {
        ("GET", x) if x.contains("channel-keys/pending") => (200, p2.lock().unwrap().clone()),
        ("GET", x) if x.contains("/members/peer/devices") => (200, serde_json::json!([{ "device_id": "peer-dev", "identity_pub_b64": pubk }]).to_string()),
        ("GET", x) if x.contains("/viewers") => (429, r#"{"message":"slow down"}"#.into()),
        _ => (200, "{}".into()),
    }).await;
    let e = engine_on(port);
    let mut list = vec![];
    for c in 0..4 { for ep in [1, 2, 20] { list.push(serde_json::json!({ "envelope_id": format!("pbk-env-{c}-{ep}"), "channel_id": format!("pbk{c}"), "epoch": ep, "ciphertext_b64": key_envelope_from(&e, &key, &format!("pbk{c}"), ep) })); } }
    *pending.lock().unwrap() = serde_json::Value::Array(list).to_string();
    let lines = || crate::diagnostics::delivery_entries().iter().filter(|d| d.message.contains("pbk") && d.message.contains("UNANSWERED")).map(|d| d.count).sum::<u32>();
    let mut deferred = 0;
    for _ in 0..8 { deferred += e.pull_channel_keys("s1").await.unwrap().deferred; }
    let count = |pat: &str| log.lock().unwrap().iter().filter(|l| l.contains(pat)).count();
    eprintln!("[battery] 8 pulls after a 429 on viewers: listings={} device-lists={} viewers={} log lines={}", count("channel-keys/pending"), count("/members/peer/devices"), count("/viewers"), lines());
    assert_eq!(count("channel-keys/pending"), 1, "one listing; the other seven pulls were held off before asking anything (it was eight)");
    assert_eq!(count("/members/peer/devices"), 1, "{}", count("/members/peer/devices"));
    assert_eq!(count("/viewers"), 1, "one refused viewers list (it was eight, one per pull)");
    assert_eq!(lines(), 1, "one log line for the whole episode (it was eight)");
    assert!(deferred >= 8, "every pull left its envelopes on the server for the follow-up: {deferred}");
    assert_eq!(e.held_epochs("pbk0").len(), 0, "nothing was judged or acked on a refusal");
}
