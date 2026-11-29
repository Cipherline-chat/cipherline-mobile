//! Calls ("huddle") channels against an in-process stand-in for `/huddles/*`, `/voice-participants`,
//! the server/channel list and the channel-key epoch routes. Shapes are the API's
//! (`servers/huddles.service.ts`, `voice-channel.service.ts getAllVoiceParticipants`).
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_net::{ApiConfig, TokenPair};
use cl_store::repo;
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;
use crate::engine::{keys as k, EngineConfig};

const SID: &str = "5e7a0000-0000-4000-8000-000000000001";
const HID: &str = "0b1c2d3e-0000-4000-8000-0123456789ab";
const ME: &str = "u-me";

#[derive(Default)]
struct Fake {
    log: Vec<String>,
    can_start: Option<bool>,
    max_calls: Option<u32>,
    registered_epoch: i64,
    calls: Vec<Value>,
    seed: Value,
    /// (`METHOD /path`, the request's `x-device-id` or "" when absent) for every request.
    hdr: Vec<(String, String)>,
}
type Shared = Arc<Mutex<Fake>>;

fn route(f: &mut Fake, method: &str, path: &str, body: &[u8]) -> (u16, String) {
    let p = path.split_once('?').map_or(path, |x| x.0).trim_start_matches("/v1").to_owned();
    f.log.push(format!("{method} {p} {}", String::from_utf8_lossy(body)));
    let ok = |v: Value| (200, v.to_string());
    match (method, p.as_str()) {
        ("GET", "/servers") => ok(json!([{ "server_id": SID, "name": "Den" }])),
        ("GET", x) if x == format!("/servers/{SID}/channels") => {
            let mut h = json!({ "channel_id": HID, "kind": "huddle", "name": "General", "my_permissions": ((1u64 << 16) | (1 << 24)).to_string(), "latest_epoch": 0 });
            if let Some(b) = f.can_start { h["can_start_call"] = b.into(); }
            if let Some(m) = f.max_calls { h["max_calls"] = m.into(); }
            ok(json!([h]))
        }
        ("GET", "/voice-participants") => ok(f.seed.clone()),
        ("GET", x) if x == format!("/huddles/{HID}/calls") => ok(Value::Array(f.calls.clone())),
        ("POST", x) if x == format!("/huddles/{HID}/calls") => {
            if f.can_start == Some(false) {
                return (403, json!({ "code": "missing_permission", "permission": "START_CALLS", "message": "nope" }).to_string());
            }
            ok(json!({ "call_id": "call-new", "huddle_id": HID, "server_id": SID, "name": "me's call", "spawner_user_id": ME, "spawned_at": "2026-11-13T10:00:00.000Z", "livekit_token": "tok", "livekit_url": "wss://lk.test" }))
        }
        ("POST", "/huddles/calls/call-a/join") => ok(json!({ "call_id": "call-a", "huddle_id": HID, "livekit_token": "tok2", "livekit_url": "wss://lk.test" })),
        ("POST", "/huddles/calls/call-a/leave") => ok(json!({ "ok": true, "destroyed": true })),
        ("POST", "/huddles/calls/call-a/move") | ("POST", "/channels/vc-1/join_voice") | ("POST", "/channels/vc-1/leave_voice") => {
            if p.ends_with("join_voice") { return ok(json!({ "session_id": "vs-1", "livekit_token": "tok-v", "livekit_url": "wss://lk.test" })); }
            ok(json!({ "ok": true }))
        }
        ("POST", x) if x == format!("/huddles/{HID}/move") => ok(json!({ "ok": true })),
        ("POST", "/huddles/calls/call-x/join") => (426, json!({ "message": "Upgrade Required", "min_version": "9.0.0" }).to_string()),
        ("GET", x) if x == format!("/channels/{HID}/epoch") => ok(json!({ "epoch": f.registered_epoch })),
        ("POST", x) if x == format!("/channels/{HID}/epoch") => {
            f.registered_epoch = 1;
            let b: Value = serde_json::from_slice(body).unwrap();
            ok(json!({ "created": true, "fingerprint_b64": b["fingerprint_b64"] }))
        }
        ("GET", x) if x.ends_with("/recipient-devices") => ok(json!([])),
        ("GET", x) if x.ends_with("/channel-keys/pending") => ok(json!([])),
        ("POST", x) if x.ends_with("/key-request") => ok(json!({ "ok": true })),
        ("GET", x) if x.ends_with("/voice-moderation") => ok(json!([
            { "user_id": "u-b", "muted_until": cl_crypto::time::to_iso(cl_net::api::now_ms() + 3_600_000), "deafened_until": null },
            { "user_id": "u-old", "muted_until": cl_crypto::time::to_iso(cl_net::api::now_ms() - 1000) },
        ])),
        ("PATCH", x) if x.ends_with("/call-mute") => ok(json!({ "ok": true })),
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
                        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
                        let mut tmp = [0u8; 16384];
                        match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                    };
                    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                    let mut lines = head.lines();
                    let mut rl = lines.next().unwrap().split(' ');
                    let (method, path) = (rl.next().unwrap().to_owned(), rl.next().unwrap().to_owned());
                    let hdrs: Vec<(String, String)> = lines.filter_map(|l| l.split_once(':')).map(|(a, b)| (a.to_ascii_lowercase(), b.trim().to_owned())).collect();
                    let len = hdrs.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse::<usize>().ok()).unwrap_or(0);
                    let dev = hdrs.iter().find(|(k, _)| k == "x-device-id").map(|(_, v)| v.clone()).unwrap_or_default();
                    st.lock().unwrap().hdr.push((format!("{method} {}", path.split_once('?').map_or(path.as_str(), |x| x.0).trim_start_matches("/v1")), dev));
                    while buf.len() < head_end + len {
                        let mut tmp = [0u8; 65536];
                        match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                    }
                    let body = buf[head_end..head_end + len].to_vec();
                    buf.drain(..head_end + len);
                    let (code, text) = route(&mut st.lock().unwrap(), &method, &path, &body);
                    let resp = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}", text.len());
                    if sock.write_all(resp.as_bytes()).await.is_err() { return; }
                }
            });
        }
    });
    port
}

async fn setup(f: Fake) -> (Shared, Arc<Engine>) {
    let fake: Shared = Arc::new(Mutex::new(f));
    let port = serve(fake.clone()).await;
    let e = Engine::open(EngineConfig {
        db_path: None,
        db_key: [5; 32],
        api: ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "d".into(),
        media_dir: None,
    }).unwrap();
    let id = cl_crypto::keys::generate_ed25519();
    e.with_store(|s| {
        repo::meta_set(s.conn(), k::USER_ID, ME).unwrap();
        repo::meta_set(s.conn(), k::DEVICE_ID, "dev-me").unwrap();
        repo::meta_set(s.conn(), k::IDENTITY_SEED, &cl_crypto::encoding::hex(&id.to_bytes())).unwrap();
    });
    e.api.set_tokens(Some(TokenPair { access: "t".into(), refresh: "r".into() }));
    e.api.set_device_id(Some("dev-me".into()));
    e.refresh_servers().await.unwrap();
    e.refresh_server_layout(SID).await.unwrap();
    (fake, e)
}

fn set_channel_key(e: &Engine, epoch: u32, key: [u8; 32]) {
    let mut kr = e.keyring(HID);
    kr.set(HID, epoch.into(), &cl_crypto::encoding::b64(&key), "2030-01-01T00:00:00.000Z", None).unwrap();
    e.save_keyring(HID, &kr).unwrap();
}

#[tokio::test]
async fn the_seed_reads_huddles_with_media_and_names() {
    let seed = json!([{
        "server_id": SID, "channels": [],
        "huddles": [{ "huddle_id": HID, "calls": [
            { "call_id": "call-a", "huddle_id": HID, "name": "Ann's call", "spawner_user_id": "u-a", "spawned_at": "2026-11-13T09:00:00.000Z",
              "participants": ["u-a", "u-b"], "media": { "u-b": { "camera": true, "screen_share": false, "muted": true, "deafened": false, "server_muted": true } } },
            { "call_id": "call-empty", "huddle_id": HID, "name": "x", "spawner_user_id": "u-c", "spawned_at": "2026-11-13T09:00:00.000Z", "participants": [] },
        ] }],
        "users": [{ "user_id": "u-a", "name": "Ann", "avatar_url": null }, { "user_id": "u-b", "name": "Bo", "avatar_url": "av-b" }],
    }]);
    let (_f, e) = setup(Fake { seed, ..Default::default() }).await;
    e.refresh_voice_participants().await.unwrap();
    let calls = e.huddle_calls(HID);
    assert_eq!(calls.len(), 1, "an empty call is not a call");
    let c = &calls[0];
    assert_eq!((c.name.as_str(), c.spawner_user_id.as_str(), c.server_id.as_deref()), ("Ann's call", "u-a", Some(SID)));
    assert_eq!(c.members.iter().map(|m| m.name.clone().unwrap()).collect::<Vec<_>>(), vec!["Ann", "Bo"]);
    let bo = &c.members[1];
    assert!(bo.camera && bo.muted && bo.server_muted && !bo.deafened);
    assert_eq!(bo.avatar_id.as_deref(), Some("av-b"));
    // The rail badge sees it.
    let p = e.server_call_presence();
    assert_eq!(p.len(), 1);
    assert_eq!(p[0].server_id, SID);
    assert_eq!(p[0].user_ids, vec!["u-a".to_string(), "u-b".to_string()]);
}

#[tokio::test]
async fn huddle_events_spawn_join_rename_media_destroy() {
    let (_f, e) = setup(Fake::default()).await;
    let mut rx = e.subscribe();
    assert!(e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "c1", "name": "Lounge", "spawner_user_id": "u-a", "spawned_at": "2026-11-13T09:00:00.000Z", "participants": ["u-a"] } })));
    assert!(matches!(rx.try_recv(), Ok(EngineEvent::VoiceStateChanged { channel_id: Some(h) }) if h == HID));
    // Idempotent.
    e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "c1", "name": "Lounge", "spawner_user_id": "u-a" } }));
    assert_eq!(e.huddle_calls(HID).len(), 1);
    e.on_call_event("huddle:participant", &json!({ "huddle_id": HID, "call_id": "c1", "user_id": "u-b", "action": "join", "display_name": "Bo" }));
    e.on_call_event("call:media_state", &json!({ "channel_id": HID, "call_id": "c1", "user_id": "u-b", "camera": false, "screen_share": true, "muted": false, "deafened": true }));
    let c = &e.huddle_calls(HID)[0];
    assert_eq!(c.members.len(), 2);
    assert!(c.members[1].screen_share && c.members[1].deafened);
    assert_eq!(c.members[1].name.as_deref(), Some("Bo"));
    e.on_call_event("huddle:call_renamed", &json!({ "huddle_id": HID, "call_id": "c1", "name": "Den talk" }));
    assert_eq!(e.huddle_calls(HID)[0].name, "Den talk");
    // A second call: joining it takes Bo out of the first (one call at a time).
    e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "c2", "name": "Two", "spawner_user_id": "u-c", "participants": ["u-c"] } }));
    e.on_call_event("huddle:participant", &json!({ "huddle_id": HID, "call_id": "c2", "user_id": "u-b", "action": "join" }));
    let calls = e.huddle_calls(HID);
    assert_eq!(calls.iter().find(|c| c.call_id == "c1").unwrap().members.len(), 1);
    assert_eq!(calls.iter().find(|c| c.call_id == "c2").unwrap().members.len(), 2);
    e.on_call_event("huddle:participant", &json!({ "huddle_id": HID, "call_id": "c1", "user_id": "u-a", "action": "leave" }));
    assert!(e.huddle_calls(HID).iter().all(|c| c.call_id != "c1"), "a call nobody is in is not shown");
    e.on_call_event("huddle:call_destroyed", &json!({ "huddle_id": HID, "call_id": "c2" }));
    assert!(e.huddle_calls(HID).is_empty());
}

#[tokio::test]
async fn spawn_returns_a_keyless_session_and_the_gate_never_connects_without_the_channel_key() {
    let (f, e) = setup(Fake { registered_epoch: 4, ..Default::default() }).await;
    let s = e.spawn_huddle_call(HID).await.unwrap();
    assert_eq!((s.call_id.as_str(), s.huddle_id.as_str(), s.livekit_token.as_str()), ("call-new", HID, "tok"));
    assert!(s.key.is_none());
    assert_eq!(e.joined_huddle_call(), Some((HID.to_owned(), "call-new".to_owned())));
    assert!(e.huddle_calls(HID)[0].members.iter().any(|m| m.user_id == ME));
    // Keyed elsewhere (epoch 4) and not held: the ensure pass requests it — and no wait connects.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(f.lock().unwrap().log.iter().any(|l| l.starts_with("POST") && l.contains("/key-request")), "{:?}", f.lock().unwrap().log);
    assert!(f.lock().unwrap().log.iter().all(|l| !(l.starts_with("POST") && l.contains(&format!("/channels/{HID}/epoch")))), "a new member never mints");
    for waited in [0, 30_000, 600_000] {
        assert!(matches!(e.voice_key_gate(HID, Some(cl_net::api::now_ms() - waited)), CallKeyGate::Blocked { .. }));
    }
    // The key lands: derived from the HUDDLE channel's Sender Key (desktop voiceChannelKey.ts).
    set_channel_key(&e, 4, [7; 32]);
    let want = cl_crypto::kdf::voice_channel_key(&[7; 32], HID, 4).unwrap();
    match e.voice_key_gate(HID, None) {
        CallKeyGate::Connect { key_b64, epoch, degraded } => {
            assert_eq!(key_b64, cl_crypto::encoding::b64(want.as_ref()));
            assert_eq!((epoch, degraded), (4, false));
        }
        g => panic!("{g:?}"),
    }
    // Not the call id: a key derived for the call id would be a key nobody else holds.
    assert_ne!(cl_crypto::kdf::voice_channel_key(&[7; 32], HID, 4).unwrap().as_ref(), cl_crypto::kdf::voice_channel_key(&[7; 32], "0b1c2d3e-0000-4000-8000-0000000000ff", 4).unwrap().as_ref());
}

#[tokio::test]
async fn a_never_keyed_calls_channel_is_minted_on_join() {
    let (f, e) = setup(Fake { registered_epoch: 0, ..Default::default() }).await;
    assert!(e.voice_key(HID).is_none());
    e.ensure_calls_channel_key(HID).await;
    assert!(f.lock().unwrap().log.iter().any(|l| l.starts_with(&format!("POST /channels/{HID}/epoch"))));
    let k = e.voice_key(HID).expect("minted epoch 1");
    assert_eq!(k.epoch, 1);
    assert!(matches!(e.voice_key_gate(HID, None), CallKeyGate::Connect { epoch: 1, .. }));
}

#[tokio::test]
async fn a_stale_key_asks_for_the_newer_epochs() {
    let (f, e) = setup(Fake { registered_epoch: 3, ..Default::default() }).await;
    set_channel_key(&e, 1, [1; 32]);
    e.ensure_calls_channel_key(HID).await;
    let log = f.lock().unwrap().log.clone();
    assert!(log.iter().any(|l| l.contains("/key-request") && l.contains("[2,3]")), "{log:?}");
}

#[tokio::test]
async fn start_calls_gate_and_call_limit_refuse_locally_and_the_server_403_reads_like_desktop() {
    let (f, e) = setup(Fake { can_start: Some(false), ..Default::default() }).await;
    let err = e.spawn_huddle_call(HID).await.unwrap_err().to_string();
    assert_eq!(err, "You don't have permission to start calls here. You can still join a call someone else has started.");
    assert!(f.lock().unwrap().log.iter().all(|l| !l.starts_with(&format!("POST /huddles/{HID}/calls"))), "refused before any request");

    let (_f, e) = setup(Fake { max_calls: Some(1), ..Default::default() }).await;
    e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "c1", "name": "x", "spawner_user_id": "u-a", "participants": ["u-a"] } }));
    let err = e.spawn_huddle_call(HID).await.unwrap_err().to_string();
    assert_eq!(err, "This Calls channel has reached its call limit (1/1)");

    // An older layout without the field (can_start_call None) falls through to the server's 403.
    let (f, e) = setup(Fake::default()).await;
    f.lock().unwrap().can_start = Some(false);
    let err = e.spawn_huddle_call(HID).await.unwrap_err().to_string();
    assert!(err.starts_with("You don't have permission to start calls here"), "{err}");
}

#[tokio::test]
async fn join_then_leave_and_the_version_floor_reads_as_an_update_prompt() {
    let (f, e) = setup(Fake::default()).await;
    e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "call-a", "name": "Ann's call", "spawner_user_id": "u-a", "participants": ["u-a"] } }));
    let s = e.join_huddle_call("call-a").await.unwrap();
    assert_eq!((s.huddle_id.as_str(), s.name.as_str(), s.spawner_user_id.as_str()), (HID, "Ann's call", "u-a"));
    assert_eq!(e.huddle_calls(HID)[0].members.len(), 2);
    e.leave_huddle_call("call-a", true).await.unwrap();
    assert!(e.joined_huddle_call().is_none());
    assert!(f.lock().unwrap().log.iter().any(|l| l == "POST /huddles/calls/call-a/leave {\"deliberate\":true}"));
    assert!(e.huddle_calls(HID).is_empty(), "destroyed: true removes the card");
    let err = e.join_huddle_call("call-x").await.unwrap_err().to_string();
    assert_eq!(err, "Update Cipherline to join calls.");
}

#[tokio::test]
async fn force_move_and_disconnect_apply_only_to_the_device_in_the_call() {
    let (_f, e) = setup(Fake::default()).await;
    let mut rx = e.subscribe();
    // Not in any call: another device of this account handles it.
    e.on_call_event("huddle:force_move", &json!({ "huddle_id": HID, "call_id": "c9", "call_name": "Nine", "livekit_url": "wss://x", "livekit_token": "t", "moved_by": "u-mod", "from_call_id": "c1" }));
    e.on_call_event("huddle:force_disconnect", &json!({ "call_id": "c1", "channel_id": HID, "by_name": "Mod" }));
    while let Ok(ev) = rx.try_recv() {
        assert!(!matches!(ev, EngineEvent::CallForceMove(_) | EngineEvent::CallForceDisconnect { .. }));
    }
    e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "call-a", "name": "A", "spawner_user_id": "u-a", "participants": ["u-a"] } }));
    e.join_huddle_call("call-a").await.unwrap();
    e.on_call_event("huddle:force_move", &json!({ "huddle_id": HID, "call_id": "c9", "call_name": "Nine", "livekit_url": "wss://x", "livekit_token": "t9", "moved_by": "u-mod", "moved_by_name": "Mod", "from_call_id": "call-a" }));
    let mv = loop {
        if let Ok(EngineEvent::CallForceMove(m)) = rx.recv().await { break m; }
    };
    assert_eq!(mv.livekit_token, "t9");
    assert_eq!(mv.notice.as_deref(), Some("You were moved to Nine by Mod."));
    assert_eq!(e.joined_huddle_call(), Some((HID.to_owned(), "c9".to_owned())));
    e.on_call_event("huddle:force_disconnect", &json!({ "call_id": "c9", "channel_id": HID, "by_name": "Ann", "reason": "creator_left" }));
    let (title, notice) = loop {
        if let Ok(EngineEvent::CallForceDisconnect { notice_title, notice, .. }) = rx.recv().await { break (notice_title, notice); }
    };
    assert_eq!((title.as_str(), notice.as_str()), ("Call ended", "Ann ended the call."));
    assert!(e.joined_huddle_call().is_none());
}

#[tokio::test]
async fn voice_moderation_list_keeps_only_live_restrictions() {
    let (f, e) = setup(Fake::default()).await;
    let list = e.refresh_voice_moderation(SID).await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(e.voice_moderation_of(SID, "u-b").is_some_and(|m| m.muted_until_ms > 0 && m.deafened_until_ms == 0));
    assert!(e.voice_moderation_of(SID, "u-old").is_none());
    e.server_call_mute(SID, "u-b", "audio", false, None).await.unwrap();
    assert!(e.voice_moderation_of(SID, "u-b").is_none());
    assert!(f.lock().unwrap().log.iter().any(|l| l.contains("/call-mute") && l.contains("\"track_type\":\"audio\"")));
    assert!(e.server_call_mute(SID, "u-b", "nope", true, None).await.is_err());
    let _ = HashMap::<String, String>::new();
}

// ── call-device-id: x-device-id on every call request, and a leave only for a call this device is in ──

fn hdr_of(f: &Shared, line: &str) -> Vec<String> {
    f.lock().unwrap().hdr.iter().filter(|(l, _)| l == line).map(|(_, d)| d.clone()).collect()
}

fn leaves(f: &Shared) -> usize {
    f.lock().unwrap().hdr.iter().filter(|(l, _)| l.ends_with("/leave") || l.ends_with("/leave_voice")).count()
}

fn spawn_call_a(e: &Engine) {
    e.on_call_event("huddle:call_spawned", &json!({ "huddle_id": HID, "call": { "call_id": "call-a", "name": "A", "spawner_user_id": "u-a", "participants": ["u-a"] } }));
}

#[tokio::test]
async fn every_server_call_request_names_this_device_by_its_registration_id() {
    let (f, e) = setup(Fake::default()).await;
    // The registration UUID the server knows this device by (meta DEVICE_ID), not any other id.
    assert_eq!(e.device_id().as_deref(), Some("dev-me"));
    e.spawn_huddle_call(HID).await.unwrap();
    spawn_call_a(&e);
    e.join_huddle_call("call-a").await.unwrap();
    e.move_call_member("call-a", "u-b").await.unwrap();
    e.move_call_member_new(HID, "u-b").await.unwrap();
    e.leave_huddle_call("call-a", true).await.unwrap();
    e.join_voice("vc-1").await.unwrap();
    e.leave_voice("vc-1").await.unwrap();
    for line in [
        format!("POST /huddles/{HID}/calls"),
        "POST /huddles/calls/call-a/join".to_owned(),
        "POST /huddles/calls/call-a/move".to_owned(),
        format!("POST /huddles/{HID}/move"),
        "POST /huddles/calls/call-a/leave".to_owned(),
        "POST /channels/vc-1/join_voice".to_owned(),
        "POST /channels/vc-1/leave_voice".to_owned(),
    ] {
        assert_eq!(hdr_of(&f, &line), vec!["dev-me".to_owned()], "{line}");
    }
}

#[tokio::test]
async fn a_leave_is_never_sent_for_a_call_this_device_is_not_in() {
    let (f, e) = setup(Fake::default()).await;
    spawn_call_a(&e);
    // Never joined here (another device of the account holds it): nothing goes out.
    e.leave_huddle_call("call-a", true).await.unwrap();
    e.leave_voice("vc-1").await.unwrap();
    assert_eq!(leaves(&f), 0);
    // Joined here, then the user leaves twice (double tap, system UI + app button): ONE request, with the header.
    e.join_huddle_call("call-a").await.unwrap();
    e.leave_huddle_call("call-a", true).await.unwrap();
    e.leave_huddle_call("call-a", true).await.unwrap();
    assert_eq!(hdr_of(&f, "POST /huddles/calls/call-a/leave"), vec!["dev-me".to_owned()]);
    e.join_voice("vc-1").await.unwrap();
    e.leave_voice("vc-1").await.unwrap();
    e.leave_voice("vc-1").await.unwrap();
    assert_eq!(hdr_of(&f, "POST /channels/vc-1/leave_voice"), vec!["dev-me".to_owned()]);
    assert_eq!(leaves(&f), 2);
    // A leave for a call other than the one we are in does not touch ours.
    e.join_voice("vc-1").await.unwrap();
    e.leave_voice("vc-other").await.unwrap();
    assert_eq!(e.joined_voice_channel().as_deref(), Some("vc-1"));
    assert_eq!(leaves(&f), 2);
}

#[tokio::test]
async fn a_duplicate_identity_teardown_sends_nothing_and_blocks_a_later_stale_leave() {
    use super::takeover::{decide_end, EndCause};
    let (f, e) = setup(Fake::default()).await;
    spawn_call_a(&e);
    e.join_huddle_call("call-a").await.unwrap();
    e.join_voice("vc-1").await.unwrap();
    let before = f.lock().unwrap().hdr.len();
    // LiveKit dropped this device with DUPLICATE_IDENTITY: the platform asks, then tears down locally.
    for id in ["call-a", "vc-1"] {
        assert!(e.in_call(id));
        let d = e.end_decision(super::takeover::cause_for_livekit_reason("DUPLICATE_IDENTITY"), id);
        assert!(d.teardown && !d.send_leave && !d.offer_rejoin && d.notice.is_some(), "{d:?}");
        e.leave_locally(id);
        assert!(!e.in_call(id));
    }
    assert!(e.joined_huddle_call().is_none() && e.joined_voice_channel().is_none());
    // The UI (or a system "end" for the stale call) still fires its leave afterwards: it goes nowhere.
    e.leave_huddle_call("call-a", true).await.unwrap();
    e.leave_voice("vc-1").await.unwrap();
    assert_eq!(f.lock().unwrap().hdr.len(), before, "not one request after the teardown");
    // Not in the call any more: even a deliberate hang-up decides "nothing".
    assert_eq!(decide_end(EndCause::UserLeave, e.in_call("call-a")), decide_end(EndCause::UserLeave, false));
    assert!(!e.end_decision(EndCause::UserLeave, "call-a").send_leave);
}
