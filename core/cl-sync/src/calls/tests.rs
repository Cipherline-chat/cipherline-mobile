//! End-to-end call tests: real engines (real identities, prekeys, v3 envelopes, encrypted stores)
//! talking to an in-process stand-in for the API's `/conversations/:id/devices`, `/messages/*` and
//! `/calls/*` routes. The stand-in mirrors the real server's rules that matter here: the device
//! list EXCLUDES the caller's own device (so a starter never receives its own `call_key`), a start
//! that finds a live session returns `joined: true`, and a second device's join is a 409.
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_net::{ApiConfig, TokenPair};
use cl_store::repo::{self, StoredPrekey};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::broadcast::Receiver;

use super::*;
use crate::engine::{keys as k, EngineConfig};

const CONV: &str = "conv-1";
const ALICE: &str = "u-alice";
const BOB: &str = "u-bob";
const CAROL: &str = "u-carol";

#[derive(Default)]
struct Fake {
    devices: Vec<Value>,
    users: HashMap<String, String>, // device → user
    inbox: HashMap<String, Vec<Value>>,
    next: u32,
    call_active: bool,
    call_known: bool,
    /// The conversation the stand-in reports for the live call (default `CONV`).
    call_conv: Option<String>,
    participants: Vec<String>,
    join_conflict: bool,
    created_ms: i64,
    ended_ms: Option<i64>,
    log: Vec<String>,
    /// (`METHOD /path`, the request's `x-device-id`) for every request.
    reqs: Vec<(String, String)>,
    sends: Vec<(String, Vec<String>)>, // (sender device, recipients)
}

type Shared = Arc<Mutex<Fake>>;

fn iso(ms: i64) -> String {
    cl_crypto::time::to_iso(ms)
}

fn route(f: &mut Fake, method: &str, path: &str, body: &[u8], dev: &str) -> (u16, String) {
    let (p, _q) = path.split_once('?').unwrap_or((path, ""));
    let p = p.trim_start_matches("/v1");
    f.log.push(format!("{method} {p}"));
    f.reqs.push((format!("{method} {p}"), dev.to_owned()));
    let ok = |v: Value| (200, v.to_string());
    let status = |f: &Fake| {
        if !f.call_known {
            return json!({ "active": false, "_status": "not_found" });
        }
        if !f.call_active {
            return json!({ "active": false, "ended_at": iso(f.ended_ms.unwrap_or(0)), "created_at": iso(f.created_ms) });
        }
        json!({ "active": true, "session_id": "call-1", "participants": f.participants.len(), "participant_ids": f.participants, "conversation_id": f.call_conv.clone().unwrap_or_else(|| CONV.to_owned()), "created_at": iso(f.created_ms), "livekit_url": "wss://lk.test" })
    };
    match (method, p) {
        ("GET", "/conversations") => ok(json!([])),
        ("GET", p) if p == format!("/conversations/{CONV}/devices") => ok(Value::Array(f.devices.iter().filter(|d| d["device_id"] != dev).cloned().collect())),
        ("POST", "/messages/send") => {
            let b: Value = serde_json::from_slice(body).unwrap();
            let rcpts: Vec<String> = b["recipient_device_ids"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
            for r in &rcpts {
                f.next += 1;
                let env = json!({ "envelope_id": format!("e{}", f.next), "conversation_id": b["conversation_id"], "envelope_type": "signal_chat", "ciphertext_b64": b["ciphertext_b64"], "sent_at_client": b["sent_at_client"], "received_at_server": iso(cl_net::api::now_ms()) });
                f.inbox.entry(r.clone()).or_default().push(env);
            }
            f.sends.push((dev.to_owned(), rcpts));
            ok(json!({ "queued": 1, "dropped": 0, "received_at_server": iso(cl_net::api::now_ms()) }))
        }
        ("GET", "/messages/pull") => ok(Value::Array(f.inbox.get(dev).cloned().unwrap_or_default())),
        ("POST", "/messages/ack") => {
            let b: Value = serde_json::from_slice(body).unwrap();
            let ids: Vec<&str> = b["envelope_ids"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            if let Some(v) = f.inbox.get_mut(dev) {
                v.retain(|e| !ids.contains(&e["envelope_id"].as_str().unwrap()));
            }
            ok(json!({ "acked": ids.len() }))
        }
        ("POST", "/calls/start") => {
            if f.call_active {
                return ok(json!({ "session_id": "call-1", "mode": "sfu", "livekit_token": "tok-join", "livekit_url": "wss://lk.test", "joined": true }));
            }
            f.call_active = true;
            f.call_known = true;
            f.created_ms = cl_net::api::now_ms();
            ok(json!({ "session_id": "call-1", "mode": "sfu", "livekit_token": "tok-start", "livekit_url": "wss://lk.test", "joined": false }))
        }
        ("POST", "/calls/call-1/join") => {
            if f.join_conflict {
                return (409, json!({ "message": "already answered" }).to_string());
            }
            if !f.call_active {
                return (404, json!({ "message": "Call session not found or inactive" }).to_string());
            }
            ok(json!({ "session_id": "call-1", "mode": "sfu", "livekit_token": "tok-join", "livekit_url": "wss://lk.test" }))
        }
        ("POST", "/calls/call-1/decline") => ok(json!({ "ok": true })),
        ("POST", "/calls/call-1/end") => {
            f.call_active = false;
            f.ended_ms = Some(cl_net::api::now_ms());
            ok(json!({ "ok": true }))
        }
        ("GET", "/calls/call-1/status") => ok(status(f)),
        ("POST", "/calls/bulk_status") => {
            let b: Value = serde_json::from_slice(body).unwrap();
            let mut m = serde_json::Map::new();
            for id in b["session_ids"].as_array().unwrap() {
                if id == "call-1" && f.call_known {
                    m.insert("call-1".into(), if f.call_active { json!({ "active": true, "created_at": iso(f.created_ms) }) } else { json!({ "active": false, "created_at": iso(f.created_ms), "ended_at": iso(f.ended_ms.unwrap_or(0)) }) });
                }
            }
            ok(Value::Object(m))
        }
        _ => (404, json!({ "message": format!("no route {method} {p}") }).to_string()),
    }
}

async fn serve(state: Shared) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let st = state.clone();
            tokio::spawn(async move {
                let mut buf: Vec<u8> = Vec::new();
                loop {
                    let head_end = loop {
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break i + 4;
                        }
                        let mut tmp = [0u8; 16384];
                        match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let mut lines = head.lines();
                    let mut rl = lines.next().unwrap().split(' ');
                    let (method, path) = (rl.next().unwrap().to_owned(), rl.next().unwrap().to_owned());
                    let hdrs: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(a, b)| (a.to_ascii_lowercase(), b.trim().to_owned())).collect();
                    let len = hdrs.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
                    let dev = hdrs.iter().find(|(k, _)| k == "x-device-id").map(|(_, v)| v.clone()).unwrap_or_default();
                    while buf.len() < head_end + len {
                        let mut tmp = [0u8; 65536];
                        match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&tmp[..n]),
                        }
                    }
                    let body = buf[head_end..head_end + len].to_vec();
                    buf.drain(..head_end + len);
                    let (code, text) = route(&mut st.lock().unwrap(), &method, &path, &body, &dev);
                    let resp = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}", text.len());
                    if sock.write_all(resp.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
        }
    });
    port
}

/// A signed-in device of `user`, with real keys, registered in the fake's roster.
fn device(port: u16, fake: &Shared, user: &str, device_id: &str) -> Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: None,
        db_key: [4; 32],
        api: ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: device_id.into(),
        media_dir: None,
    })
    .unwrap();
    let id = cl_crypto::keys::generate_ed25519();
    let bundle = cl_crypto::identity::generate_bundle(&id);
    e.with_store(|s| {
        let c = s.conn();
        repo::meta_set(c, k::USER_ID, user).unwrap();
        repo::meta_set(c, k::DEVICE_ID, device_id).unwrap();
        repo::meta_set(c, k::IDENTITY_SEED, &cl_crypto::encoding::hex(&id.to_bytes())).unwrap();
        let spk = &bundle.signed_prekey;
        repo::put_prekey(c, "spk", &StoredPrekey { id: spk.id, private: spk.private.clone(), pub_b64: spk.pub_b64.clone(), sig_b64: Some(spk.sig_b64.clone()) }, 1).unwrap();
        repo::upsert_conversation(c, &repo::Conversation { id: CONV.into(), kind: "dm".into(), title: None, other_user_id: Some(BOB.into()), created_at: "2026-11-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap();
    });
    e.api.set_tokens(Some(TokenPair { access: "t".into(), refresh: "r".into() }));
    e.api.set_device_id(Some(device_id.into()));
    let mut f = fake.lock().unwrap();
    f.users.insert(device_id.into(), user.into());
    f.devices.push(json!({
        "device_id": device_id, "user_id": user, "username": user,
        "spk_pub_b64": bundle.signed_prekey.pub_b64, "spk_id": bundle.signed_prekey.id, "sig_b64": bundle.signed_prekey.sig_b64,
        "identity_pub_b64": bundle.identity_key_pub_b64,
    }));
    e
}

async fn setup() -> (Shared, u16) {
    let fake: Shared = Default::default();
    let port = serve(fake.clone()).await;
    (fake, port)
}

/// Wait for an event matching `pick`, draining `rx`.
async fn expect_event<T>(rx: &mut Receiver<EngineEvent>, what: &str, mut pick: impl FnMut(&EngineEvent) -> Option<T>) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(8);
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Ok(ev)) => {
                if let Some(v) = pick(&ev) {
                    return v;
                }
            }
            Ok(Err(_)) => continue,
            Err(_) => panic!("timed out waiting for {what}"),
        }
    }
}

fn no_event(rx: &mut Receiver<EngineEvent>, mut pick: impl FnMut(&EngineEvent) -> bool) -> bool {
    while let Ok(ev) = rx.try_recv() {
        if pick(&ev) {
            return true;
        }
    }
    false
}

fn rows(e: &Engine, conv: &str) -> Vec<repo::Message> {
    e.with_store(|s| repo::messages_before(s.conn(), conv, None, 50)).unwrap()
}

#[tokio::test]
async fn starter_records_its_own_key_and_the_callee_rings_with_the_same_key() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let a2 = device(port, &fake, ALICE, "dev-a2");
    let mut b_events = b.subscribe();
    let mut a2_events = a2.subscribe();

    let s = a.start_call(CONV).await.unwrap();
    assert!(s.is_initiator && !s.joined);
    assert_eq!(s.livekit_url, "wss://lk.test");
    assert_eq!(s.livekit_token, "tok-start");
    // The starting device never receives its own call_key: it must hold the key from `start_call`.
    let a_key = s.key.clone().expect("the starter holds its own key");
    assert_eq!(a_key.epoch, 1);
    assert_eq!(a.call_key(CONV, "call-1"), Some(a_key.clone()));
    {
        let f = fake.lock().unwrap();
        let (from, rcpts) = f.sends.last().unwrap();
        assert_eq!(from, "dev-a1");
        assert!(rcpts.contains(&"dev-b1".to_string()) && rcpts.contains(&"dev-a2".to_string()), "fan-out includes the sender's OWN other devices");
        assert!(!rcpts.contains(&"dev-a1".to_string()), "never this device");
    }
    // The call bar shows on the starter's own thread, WITHOUT the key.
    let r = rows(&a, CONV);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].kind, "call_key");
    assert!(!r[0].content_json.contains("e2ee_key_b64"), "the key never rests in the thread");

    // Bob's device pulls: the same key, a call bar, and a RING.
    b.drain().await.unwrap();
    let ring = expect_event(&mut b_events, "IncomingCall", |ev| if let EngineEvent::IncomingCall(i) = ev { Some(i.clone()) } else { None }).await;
    assert_eq!((ring.call_id.as_str(), ring.conversation_id.as_str(), ring.caller_user_id.as_str()), ("call-1", CONV, ALICE));
    let b_key = b.call_key(CONV, "call-1").expect("callee got the key");
    assert_eq!(b_key.key_b64, a_key.key_b64);
    assert_eq!(b.incoming_calls().len(), 1);
    let r = rows(&b, CONV);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].kind, "call_key");
    assert!(!r[0].content_json.contains("e2ee_key_b64"));
    assert!(matches!(b.call_key_gate(CONV, "call-1", None), CallKeyGate::Connect { degraded: false, .. }));

    // The starter's OTHER device learns the key (self fan-out) but does not ring for its own call.
    a2.drain().await.unwrap();
    assert_eq!(a2.call_key(CONV, "call-1").unwrap().key_b64, a_key.key_b64);
    assert!(!no_event(&mut a2_events, |ev| matches!(ev, EngineEvent::IncomingCall(_))), "own call must not ring own device");
    assert!(a2.incoming_calls().is_empty());
}

#[tokio::test]
async fn answering_joins_and_stops_the_ring() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    let a_session = a.start_call(CONV).await.unwrap();
    b.drain().await.unwrap();
    expect_event(&mut b_events, "IncomingCall", |ev| matches!(ev, EngineEvent::IncomingCall(_)).then_some(())).await;
    let s = b.accept_call("call-1").await.unwrap();
    assert_eq!((s.call_id.as_str(), s.livekit_token.as_str()), ("call-1", "tok-join"));
    assert_eq!(s.key.unwrap().key_b64, a_session.key.unwrap().key_b64, "answering gets the key the caller sent");
    assert!(b.incoming_calls().is_empty());
    assert_eq!(b.active_call(), Some((CONV.into(), "call-1".into(), false)));
    expect_event(&mut b_events, "ring stopped (answered)", |ev| matches!(ev, EngineEvent::CallRingStopped { reason: RingStop::Answered, .. }).then_some(())).await;
}

#[tokio::test]
async fn a_merged_start_does_not_broadcast_and_uses_the_original_key() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let first = a.start_call(CONV).await.unwrap();
    b.drain().await.unwrap();
    let sends_before = fake.lock().unwrap().sends.len();
    // Bob presses Call at the same moment: the server merges him into the existing session.
    let s = b.start_call(CONV).await.unwrap();
    assert!(s.joined && !s.is_initiator);
    assert_eq!(fake.lock().unwrap().sends.len(), sends_before, "a merged start must NOT broadcast a call_key");
    assert_eq!(s.key.unwrap().key_b64, first.key.unwrap().key_b64, "the key comes from the store, not a fresh one");
    assert_eq!(rows(&b, CONV).len(), 1, "no second call bar");
}

#[tokio::test]
async fn the_gate_never_connects_without_a_key() {
    let (fake, port) = setup().await;
    let b = device(port, &fake, BOB, "dev-b1");
    // Joined a live call whose key never arrived (desktop 1.0.15 connected in plaintext here).
    fake.lock().unwrap().call_active = true;
    fake.lock().unwrap().call_known = true;
    let s = b.join_call(CONV, "call-1").await.unwrap();
    assert!(s.key.is_none());
    for waited in [0, 5_000, 25_000, 600_000] {
        let g = b.call_key_gate(CONV, "call-1", Some(cl_net::api::now_ms() - waited));
        assert!(matches!(g, CallKeyGate::Blocked { .. }), "waited {waited}ms: {g:?}");
    }
    assert!(matches!(b.call_key_gate(CONV, "call-1", Some(cl_net::api::now_ms() - 25_000)), CallKeyGate::Blocked { stalled: true }));
    assert!(b.wait_for_call_key(CONV, "call-1", 50).await.is_none(), "fail-closed on timeout");
}

#[tokio::test]
async fn wait_for_call_key_wakes_when_the_key_lands() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    // Bob's phone answered from a push before the call_key message was pulled.
    fake.lock().unwrap().call_active = true;
    fake.lock().unwrap().call_known = true;
    b.join_call(CONV, "call-1").await.unwrap();
    assert!(b.call_key(CONV, "call-1").is_none());
    // The initiator's broadcast is in Bob's mailbox (sent before Bob joined).
    let key = new_key();
    let content = json!({ "client_msg_id": "m1", "type": "call_key", "call_id": "call-1", "epoch": 1, "e2ee_key_b64": key, "key_id": "initial", "rotates_at": iso(cl_net::api::now_ms() + 600_000) });
    a.send_control_to(CONV, &content, None).await.unwrap();
    let b2 = b.clone();
    let waiter = tokio::spawn(async move { b2.wait_for_call_key(CONV, "call-1", 5_000).await });
    tokio::time::sleep(Duration::from_millis(100)).await;
    b.drain().await.unwrap();
    assert_eq!(waiter.await.unwrap().unwrap().key_b64, key);
}

fn new_key() -> String {
    cl_crypto::encoding::b64(cl_crypto::blob::generate_file_key().as_ref())
}

#[tokio::test]
async fn a_joiner_without_the_key_gets_it_from_a_connected_holder() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let c = device(port, &fake, CAROL, "dev-c1");
    let s = a.start_call(CONV).await.unwrap();
    // Alice is connected to the room; Carol was never sent the first broadcast (joins late).
    a.call_room_state("call-1", true, vec![ALICE.into()]);
    fake.lock().unwrap().participants = vec![ALICE.into()];
    // Drop the initial broadcast from Carol's mailbox: she is a late joiner.
    fake.lock().unwrap().inbox.remove("dev-c1");
    let _ = b;
    c.join_call(CONV, "call-1").await.unwrap();
    assert!(c.call_key(CONV, "call-1").is_none());
    let mut c_events = c.subscribe();
    // REQUEST (1 s) → Alice pulls it → RESPOND (jitter ≤ 1.5 s) → Carol pulls the share.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        a.drain().await.unwrap();
        c.drain().await.unwrap();
        if c.call_key(CONV, "call-1").is_some() {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "the joiner never got the key");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    assert_eq!(c.call_key(CONV, "call-1").unwrap().key_b64, s.key.unwrap().key_b64);
    expect_event(&mut c_events, "CallKeyChanged", |ev| matches!(ev, EngineEvent::CallKeyChanged { .. }).then_some(())).await;
    // A `share` is control: no extra call bar, and Carol is not rung by it.
    assert!(rows(&c, CONV).iter().all(|m| m.kind != "call_key"));
    assert!(c.incoming_calls().is_empty());
    c.hang_up("call-1", 2).await;
    a.hang_up("call-1", 2).await;
}

#[tokio::test]
async fn only_a_connected_holder_answers_a_key_request() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    a.start_call(CONV).await.unwrap();
    // Alice's room is NOT connected: she must not hand the key out.
    assert_eq!(a.handle_key_request(CONV, "call-1", BOB, "dev-b1", true), "not_connected");
    a.call_room_state("call-1", true, vec![]);
    assert_eq!(a.handle_key_request(CONV, "call-1", BOB, "dev-b1", false), "untrusted");
    assert_eq!(a.handle_key_request(CONV, "call-1", BOB, "dev-a1", true), "self_device");
    assert_eq!(a.handle_key_request(CONV, "call-1", BOB, "dev-b1", true), "scheduled");
    assert_eq!(a.handle_key_request(CONV, "call-1", BOB, "dev-b1", true), "rate_limited");
    assert_eq!(a.handle_key_request(CONV, "other-call", BOB, "dev-b1", true), "not_connected");
    let _ = (b, fake);
}

#[tokio::test]
async fn a_call_that_already_ended_never_rings() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    a.start_call(CONV).await.unwrap();
    a.end_call("call-1").await.unwrap();
    b.drain().await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!no_event(&mut b_events, |ev| matches!(ev, EngineEvent::IncomingCall(_))), "a stale call must not ring");
    assert!(b.incoming_calls().is_empty());
    // …but the key is still recorded and the history bar exists.
    assert_eq!(rows(&b, CONV).len(), 1);
}

/// security-3 L-5: a `call_key` sent in conversation A that names a live call of conversation B must not ring.
#[tokio::test]
async fn a_call_key_naming_another_conversations_call_does_not_ring() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    {
        let mut f = fake.lock().unwrap();
        f.call_active = true;
        f.call_known = true;
        f.call_conv = Some("conv-OTHER".into());
    }
    let content = json!({ "client_msg_id": "m1", "type": "call_key", "call_id": "call-1", "epoch": 1, "e2ee_key_b64": new_key(), "key_id": "initial", "rotates_at": iso(cl_net::api::now_ms() + 60_000) });
    a.send_control_to(CONV, &content, None).await.unwrap();
    b.drain().await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(!no_event(&mut b_events, |ev| matches!(ev, EngineEvent::IncomingCall(_))), "a call of another conversation must not ring here");
    assert!(b.incoming_calls().is_empty());
}

#[test]
fn the_ring_conversation_rule() {
    assert!(ring_matches_call_conversation(Some("c1"), "c1"));
    assert!(!ring_matches_call_conversation(Some("c2"), "c1"));
    assert!(ring_matches_call_conversation(None, "c1"), "an older server that does not say keeps today's behaviour");
    assert!(ring_matches_call_conversation(Some(""), "c1"));
}

#[tokio::test]
async fn a_call_key_for_an_expired_window_does_not_ring() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    {
        let mut f = fake.lock().unwrap();
        f.call_active = true;
        f.call_known = true;
    }
    let content = json!({ "client_msg_id": "m1", "type": "call_key", "call_id": "call-1", "epoch": 1, "e2ee_key_b64": new_key(), "key_id": "initial", "rotates_at": iso(cl_net::api::now_ms() - 1_000) });
    a.send_control_to(CONV, &content, None).await.unwrap();
    b.drain().await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!no_event(&mut b_events, |ev| matches!(ev, EngineEvent::IncomingCall(_))));
}

#[tokio::test]
async fn mid_call_keys_are_control_not_rows_and_never_ring() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    {
        let mut f = fake.lock().unwrap();
        f.call_active = true;
        f.call_known = true;
    }
    let k1 = new_key();
    let k2 = new_key();
    for (key, epoch, key_id) in [(&k1, 1, "initial"), (&k2, 2, "rotate-2")] {
        let content = json!({ "client_msg_id": format!("m{epoch}"), "type": "call_key", "call_id": "call-1", "epoch": epoch, "e2ee_key_b64": key, "key_id": key_id, "rotates_at": iso(cl_net::api::now_ms() + 600_000) });
        a.send_control_to(CONV, &content, None).await.unwrap();
    }
    // Initial rings once; the rotation then moves the epoch forward without a second bar.
    b.drain().await.unwrap();
    expect_event(&mut b_events, "IncomingCall", |ev| matches!(ev, EngineEvent::IncomingCall(_)).then_some(())).await;
    let held = b.call_key(CONV, "call-1").unwrap();
    assert_eq!((held.epoch, held.key_b64.as_str()), (2, k2.as_str()));
    assert_eq!(held.ring_index, gate::ring_index_for_epoch(2));
    assert_eq!(rows(&b, CONV).len(), 1, "only the call's start is a bar");
    // A replayed older epoch (and a different key at the same epoch) are refused.
    for (key, epoch) in [(&k1, 1), (&new_key(), 2)] {
        let content = json!({ "client_msg_id": format!("r{epoch}"), "type": "call_key", "call_id": "call-1", "epoch": epoch, "e2ee_key_b64": key, "key_id": "share", "rotates_at": iso(cl_net::api::now_ms() + 600_000) });
        a.send_control_to(CONV, &content, None).await.unwrap();
    }
    b.drain().await.unwrap();
    assert_eq!(b.call_key(CONV, "call-1").unwrap().key_b64, k2);
}

#[tokio::test]
async fn ws_events_surface_and_stop_the_ring() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    a.start_call(CONV).await.unwrap();
    b.drain().await.unwrap();
    expect_event(&mut b_events, "IncomingCall", |ev| matches!(ev, EngineEvent::IncomingCall(_)).then_some(())).await;

    // Our own join's echo is ignored; another device's win stops the ring.
    assert!(b.on_call_event("call:answered_elsewhere", &json!({ "session_id": "call-1", "device_id": "dev-b1" })));
    assert_eq!(b.incoming_calls().len(), 1);
    assert!(b.on_call_event("call:answered_elsewhere", &json!({ "session_id": "call-1", "device_id": "dev-b2" })));
    expect_event(&mut b_events, "answered elsewhere", |ev| matches!(ev, EngineEvent::CallAnsweredElsewhere { .. }).then_some(())).await;
    assert!(b.incoming_calls().is_empty());

    assert!(b.on_call_event("call:solo_kick", &json!({ "session_id": "call-1" })));
    expect_event(&mut b_events, "solo kick", |ev| matches!(ev, EngineEvent::CallSoloKick { call_id } if call_id == "call-1").then_some(())).await;
    assert!(b.on_call_event("call:ended", &json!({ "session_id": "call-1" })));
    expect_event(&mut b_events, "ended", |ev| matches!(ev, EngineEvent::CallEnded { call_id } if call_id == "call-1").then_some(())).await;
    // A call that ended can never ring afterwards.
    b.maybe_ring(CONV, "call-1", ALICE);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(b.incoming_calls().is_empty());
    assert!(!b.on_call_event("something:else", &json!({})));
}

#[tokio::test]
async fn the_push_wakes_the_app_to_ring_and_call_end_stops_it() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    a.start_call(CONV).await.unwrap();
    // `{t:call, call_id}` arrives while the app is asleep: pull, and report the live ring.
    let ring = b.on_push_call("call-1").await.expect("the push rings");
    assert_eq!(ring.caller_user_id, ALICE);
    let mut ev = b.subscribe();
    b.on_push_call_end("call-1");
    expect_event(&mut ev, "ring stopped", |e| matches!(e, EngineEvent::CallRingStopped { reason: RingStop::Ended, .. }).then_some(())).await;
    assert!(b.incoming_calls().is_empty());
}

#[tokio::test]
async fn a_second_device_losing_the_answer_race_gets_the_desktop_wording() {
    let (fake, port) = setup().await;
    let b = device(port, &fake, BOB, "dev-b1");
    fake.lock().unwrap().call_active = true;
    fake.lock().unwrap().call_known = true;
    fake.lock().unwrap().join_conflict = true;
    let err = b.join_call(CONV, "call-1").await.unwrap_err();
    assert_eq!(err.to_string(), "This call was already answered on your other device.");
    assert!(b.active_call().is_none());
}

#[tokio::test]
async fn hang_up_ends_the_call_only_for_a_lone_initiator() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    // Someone to send the key to: a start whose key reaches nobody else is refused (call-key-ios).
    let _b = device(port, &fake, BOB, "dev-b1");
    a.start_call(CONV).await.unwrap();
    a.hang_up("call-1", 2).await;
    assert!(fake.lock().unwrap().call_active, "someone else is in it: leaving is not ending");
    a.start_call(CONV).await.unwrap(); // merges back in (joined)
    let b = device(port, &fake, BOB, "dev-b1");
    b.join_call(CONV, "call-1").await.unwrap();
    b.hang_up("call-1", 1).await;
    assert!(fake.lock().unwrap().call_active, "a joiner leaving never ends it");
    // Alice started it the first time; her second entry was a merge, so is not the initiator.
    a.hang_up("call-1", 1).await;
    assert!(fake.lock().unwrap().call_active);
    // A fresh start, alone, then hang up: that cancels the ring.
    fake.lock().unwrap().call_active = false;
    let c = device(port, &fake, CAROL, "dev-c1");
    let _ = c; // (not in the roster the starter fans out to is fine)
    a.start_call(CONV).await.unwrap();
    a.hang_up("call-1", 1).await;
    assert!(!fake.lock().unwrap().call_active, "a lone initiator's hang-up cancels the call");
}

#[tokio::test]
async fn call_bars_get_their_state_and_duration_from_bulk_status() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    a.start_call(CONV).await.unwrap();
    b.drain().await.unwrap();
    assert_eq!(b.call_row("call-1").state, "unknown");
    b.refresh_call_rows(CONV).await.unwrap();
    assert_eq!(b.call_row("call-1").state, "active");
    fake.lock().unwrap().created_ms = cl_net::api::now_ms() - 83_000;
    fake.lock().unwrap().ended_ms = Some(cl_net::api::now_ms());
    fake.lock().unwrap().call_active = false;
    b.refresh_call_rows(CONV).await.unwrap();
    let r = b.call_row("call-1");
    assert_eq!(r.state, "ended");
    assert_eq!(format_call_duration(r.duration_secs.unwrap()), "01:23");
    // An ended call whose end time the server did not give has no duration (it must not keep counting).
    {
        let mut st = b.calls_lock();
        let row = st.rows.get_mut("call-1").unwrap();
        row.ended_at_ms = None;
    }
    let r = b.call_row("call-1");
    assert_eq!(r.state, "ended");
    assert_eq!(r.duration_secs, None);
    {
        let mut st = b.calls_lock();
        st.rows.get_mut("call-1").unwrap().ended_at_ms = Some(cl_net::api::now_ms());
    }
    // Once ended it is not asked again.
    let before = fake.lock().unwrap().log.iter().filter(|l| l.ends_with("bulk_status")).count();
    b.refresh_call_rows(CONV).await.unwrap();
    assert_eq!(fake.lock().unwrap().log.iter().filter(|l| l.ends_with("bulk_status")).count(), before);
}

#[test]
fn duration_format_matches_desktop() {
    assert_eq!(format_call_duration(0), "00:00");
    assert_eq!(format_call_duration(83), "01:23");
    assert_eq!(format_call_duration(3_599), "59:59");
    assert_eq!(format_call_duration(3_600), "1:00:00");
    assert_eq!(format_call_duration(3_725), "1:02:05");
}

#[test]
fn call_key_content_is_validated_like_desktop() {
    let good = json!({ "type": "call_key", "call_id": "c", "epoch": 1, "e2ee_key_b64": "K" });
    assert!(call_key_problem(&good).is_none());
    assert!(call_key_problem(&json!({ "type": "call_key", "epoch": 1, "e2ee_key_b64": "K" })).is_some());
    assert!(call_key_problem(&json!({ "type": "call_key", "call_id": "c", "e2ee_key_b64": "K" })).is_some(), "epoch is required");
    assert!(call_key_problem(&json!({ "type": "call_key", "call_id": "c", "epoch": "1", "e2ee_key_b64": "K" })).is_some());
    assert!(call_key_problem(&json!({ "type": "call_key", "call_id": "c", "epoch": 1 })).is_some());
    assert!(call_key_request_problem(&json!({ "type": "call_key_request" })).is_some());
    assert!(is_call_key_control(&json!({ "type": "call_key", "key_id": "share" })));
    assert!(is_call_key_control(&json!({ "type": "call_key", "key_id": "mint" })));
    assert!(is_call_key_control(&json!({ "type": "call_key", "key_id": "rotate-7" })));
    assert!(!is_call_key_control(&json!({ "type": "call_key", "key_id": "initial" })));
    assert!(!is_call_key_control(&json!({ "type": "call_key" })), "an older client's start has no key_id");
}

#[tokio::test]
async fn voice_roster_seeds_then_follows_events() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let mut ev = a.subscribe();
    a.on_voice_state(&json!({ "channel_id": "ch-1", "user_id": "u-x", "action": "join", "display_name": "Xena" }));
    expect_event(&mut ev, "voice state", |e| matches!(e, EngineEvent::VoiceStateChanged { channel_id: Some(c) } if c == "ch-1").then_some(())).await;
    let m = a.voice_members("ch-1");
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].name.as_deref(), Some("Xena"));
    a.on_voice_media_state(&json!({ "channel_id": "ch-1", "call_id": "s1", "user_id": "u-x", "camera": true, "screen_share": false, "muted": true, "deafened": false, "server_muted": true }));
    let m = a.voice_members("ch-1");
    assert!(m[0].camera && m[0].muted && m[0].server_muted && !m[0].deafened);
    expect_event(&mut ev, "media state", |e| matches!(e, EngineEvent::CallMediaState { muted: true, .. }).then_some(())).await;
    // A re-join starts with nothing on.
    a.on_voice_state(&json!({ "channel_id": "ch-1", "user_id": "u-x", "action": "join" }));
    assert!(!a.voice_members("ch-1")[0].muted);
    a.on_voice_state(&json!({ "channel_id": "ch-1", "user_id": "u-x", "action": "leave" }));
    assert!(a.voice_members("ch-1").is_empty());
    assert!(a.voice_presence().is_empty());
}

#[tokio::test]
async fn voice_key_is_derived_from_the_channel_key_and_gated() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let ch = "0b1c2d3e-0000-4000-8000-0123456789ab";
    assert!(a.voice_key(ch).is_none());
    assert!(matches!(a.voice_key_gate(ch, None), CallKeyGate::Blocked { stalled: false }));
    let sender_key = [9u8; 32];
    let mut kr = cl_crypto::channel::keyring::ChannelKeyring::new();
    let key_b64 = cl_crypto::encoding::b64(&sender_key);
    kr.set(ch, 2, &key_b64, "2030-01-01T00:00:00.000Z", None).unwrap();
    a.save_keyring(ch, &kr).unwrap();
    let k = a.voice_key(ch).unwrap();
    assert_eq!(k.epoch, 2);
    let want = cl_crypto::kdf::voice_channel_key(&sender_key, ch, 2).unwrap();
    assert_eq!(k.key_b64, cl_crypto::encoding::b64(want.as_ref()));
    assert!(matches!(a.voice_key_gate(ch, None), CallKeyGate::Connect { epoch: 2, degraded: false, .. }));
}

#[tokio::test]
async fn declined_elsewhere_stops_the_ring_but_our_own_echo_does_not() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let b = device(port, &fake, BOB, "dev-b1");
    let mut b_events = b.subscribe();
    a.start_call(CONV).await.unwrap();
    b.drain().await.unwrap();
    expect_event(&mut b_events, "IncomingCall", |ev| matches!(ev, EngineEvent::IncomingCall(_)).then_some(())).await;
    assert!(b.on_call_event("call:declined_elsewhere", &json!({ "session_id": "call-1", "device_id": "dev-b1" })));
    assert_eq!(b.incoming_calls().len(), 1, "our own decline's echo is ignored");
    assert!(b.on_call_event("call:declined_elsewhere", &json!({ "session_id": "call-1", "device_id": "dev-b2" })));
    expect_event(&mut b_events, "ring stopped", |ev| matches!(ev, EngineEvent::CallRingStopped { reason: RingStop::DeclinedElsewhere, .. }).then_some(())).await;
    assert!(b.incoming_calls().is_empty());
}

// ── call-device-id ──

fn devs(fake: &Shared, line: &str) -> Vec<String> {
    fake.lock().unwrap().reqs.iter().filter(|(l, _)| l == line).map(|(_, d)| d.clone()).collect()
}

#[tokio::test]
async fn dm_call_requests_carry_the_registration_id_and_hang_up_is_gated_on_the_call() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    // Someone to send the key to: a start whose key reaches nobody else is refused (call-key-ios).
    let _b = device(port, &fake, BOB, "dev-b1");
    a.start_call(CONV).await.unwrap();
    assert_eq!(devs(&fake, "POST /calls/start"), vec!["dev-a1".to_owned()]);
    // A hang-up that names a call this device is not in does nothing, even for the initiator, alone.
    a.hang_up("call-OTHER", 1).await;
    assert!(fake.lock().unwrap().call_active);
    assert!(a.active_call().is_some());
    a.hang_up("call-1", 1).await;
    assert_eq!(devs(&fake, "POST /calls/call-1/end"), vec!["dev-a1".to_owned()], "exactly one end, with the header");
    // Hanging up again (double tap / system UI after the app button) sends nothing more.
    a.hang_up("call-1", 1).await;
    assert_eq!(devs(&fake, "POST /calls/call-1/end").len(), 1);

    // Join: header present. Then LiveKit drops this device with DUPLICATE_IDENTITY: local teardown, no end ever.
    fake.lock().unwrap().call_active = true;
    let b = device(port, &fake, BOB, "dev-b1");
    b.join_call(CONV, "call-1").await.unwrap();
    assert_eq!(devs(&fake, "POST /calls/call-1/join"), vec!["dev-b1".to_owned()]);
    assert!(b.in_call("call-1"));
    b.leave_locally("call-1");
    assert!(b.active_call().is_none());
    b.hang_up("call-1", 1).await;
    assert_eq!(devs(&fake, "POST /calls/call-1/end").len(), 1, "no new end after the teardown");

    // Decline keeps its semantics: allowed without being in the call, header present, ring dismissed.
    let c = device(port, &fake, CAROL, "dev-c1");
    assert!(!c.in_call("call-1"));
    c.decline_call("call-1").await.unwrap();
    assert_eq!(devs(&fake, "POST /calls/call-1/decline"), vec!["dev-c1".to_owned()]);
}

/// call-key-ios (2026-11-25): a start whose key cannot be wrapped for ANY other person's device (here the callee's only
/// device lists no usable signed prekey) used to return Ok — the server had already rung the callee, who could then only
/// sit keyless until it gave up. It must fail like a failed send: the session is ended and nothing is left ringing.
#[tokio::test]
async fn a_start_whose_key_reaches_no_other_device_is_ended_not_left_ringing() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let _a2 = device(port, &fake, ALICE, "dev-a2");
    let _b = device(port, &fake, BOB, "dev-b1");
    {
        let mut f = fake.lock().unwrap();
        for d in f.devices.iter_mut().filter(|d| d["device_id"] == "dev-b1") {
            d.as_object_mut().unwrap().remove("spk_pub_b64");
        }
    }
    let r = a.start_call(CONV).await;
    let err = r.err().expect("a key nobody else can receive must not start a call");
    assert!(err.to_string().contains("encryption key"), "says why: {err}");
    let f = fake.lock().unwrap();
    assert!(f.log.iter().any(|l| l == "POST /calls/call-1/end"), "the ringing session is ended: {:?}", f.log);
    assert!(!f.call_active);
    drop(f);
    assert!(a.active_call().is_none(), "no active call left behind");
    assert!(a.call_key(CONV, "call-1").is_none(), "the unsent key is forgotten");
}

/// Control for the test above: one reachable device of the other person is enough.
#[tokio::test]
async fn a_start_whose_key_reaches_one_other_device_goes_ahead() {
    let (fake, port) = setup().await;
    let a = device(port, &fake, ALICE, "dev-a1");
    let _b1 = device(port, &fake, BOB, "dev-b1");
    let _b2 = device(port, &fake, BOB, "dev-b2");
    {
        let mut f = fake.lock().unwrap();
        for d in f.devices.iter_mut().filter(|d| d["device_id"] == "dev-b1") {
            d.as_object_mut().unwrap().remove("spk_pub_b64");
        }
    }
    let s = a.start_call(CONV).await.expect("bob's second device can receive the key");
    assert!(s.is_initiator && s.key.is_some());
    let f = fake.lock().unwrap();
    assert_eq!(f.sends.last().unwrap().1, vec!["dev-b2".to_string()]);
}
