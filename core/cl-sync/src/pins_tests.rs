//! Channel pins end to end against a faked API: the pin list (`GET /channels/:cid/saves`) names SERVER row ids; the phone must
//! resolve them under every id shape a stored row can have, fetch the ones it does not hold, and drop them again on unpin.

use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use crate::engine::Engine;
use cl_store::repo;

const S: &str = "11111111-1111-4111-8111-111111111111";
const CH: &str = "22222222-2222-4222-8222-222222222222";
const OLD: &str = "33333333-3333-4333-8333-333333333333";
const NEW: &str = "44444444-4444-4444-8444-444444444444";
const CMID: &str = "cmid-recent";

async fn serve(log: Arc<Mutex<Vec<String>>>, route: impl Fn(&str, &str) -> (u16, String) + Send + Sync + 'static) -> u16 {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let route = Arc::new(route);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { break };
            let (log, route) = (log.clone(), route.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let mut first = head.lines().next().unwrap_or("").split(' ');
                let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                log.lock().unwrap().push(format!("{m} {p}"));
                let (code, body) = route(&m, &p);
                let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            });
        }
    });
    port
}

fn engine_on(port: u16) -> Arc<Engine> {
    let e = Engine::open(crate::engine::EngineConfig {
        db_path: None, db_key: [9; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: None,
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    e
}

fn api_row(e: &Engine, key: &[u8; 32], text: &str, cm: &str, sid: &str, at: &str) -> serde_json::Value {
    use cl_crypto::channel::{encrypt_channel_message, ChannelSender};
    let identity = e.identity().unwrap();
    let wire = encrypt_channel_message(key, CH, 1, &format!(r#"{{"type":"text","text":"{text}","client_msg_id":"{cm}"}}"#),
        ChannelSender { user_id: Some("user-a"), device_id: Some("dev-1") }, &identity).unwrap();
    serde_json::json!({ "id": sid, "kind": "message", "sender_user_id": "user-a", "sender_device_id": "dev-1",
        "sender_identity_pub_b64": cl_crypto::encoding::b64(identity.verifying_key().as_bytes()), "epoch": wire.epoch,
        "nonce_b64": wire.nonce_b64, "ciphertext_b64": wire.ciphertext_b64, "signature_b64": wire.signature_b64, "created_at": at })
}

fn keyed(e: &Engine, key: &[u8; 32]) {
    use cl_crypto::time::to_iso;
    use cl_net::api::now_ms;
    let layout = crate::servers::ServerLayout { channels: vec![crate::servers::Channel {
        channel_id: CH.into(), server_id: S.into(), kind: "text".into(), name: "x".into(), my_permissions: "4294918143".into(), latest_epoch: 1, ..Default::default() }], ..Default::default() };
    e.cache_put_pub(&format!("server_layout_v1:{S}"), &layout).unwrap();
    let mut kr = cl_crypto::channel::keyring::ChannelKeyring::new();
    kr.set(CH, 1, &cl_crypto::encoding::b64(key), &to_iso(now_ms() + 86_400_000), None).unwrap();
    e.save_keyring(CH, &kr).unwrap();
}

fn pinned_texts(e: &Engine) -> Vec<String> {
    e.pinned_messages(CH).into_iter().map(|m| m.body_text.unwrap_or_default()).collect()
}

fn saves(pinned: &[&str]) -> String {
    serde_json::Value::Array(pinned.iter().map(|id| serde_json::json!({ "pin_id": "p", "server_id": S, "channel_id": CH, "message_id": id, "pinned_by_user_id": "u", "is_pinned": true, "attachment_ids": [] })).collect()).to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pin_on_a_message_the_phone_never_paged_to_is_fetched_by_id_and_shown() {
    let key = [3u8; 32];
    let log = Arc::new(Mutex::new(vec![]));
    let pinned = Arc::new(Mutex::new(vec![OLD, NEW]));
    let key = key;
    // Serve the old row for the by-id fetch; the recent one is stored by a normal page sync.
    let rows = Arc::new(Mutex::new(serde_json::json!([])));
    let r2 = rows.clone();
    let port2 = serve(log.clone(), {
        let p3 = pinned.clone();
        move |m, p| match (m, p) {
            ("GET", p) if p.contains("/saves") => (200, saves(&p3.lock().unwrap())),
            ("GET", p) if p.contains("/messages") => (200, r2.lock().unwrap().to_string()),
            _ => (200, "[]".into()),
        }
    }).await;
    let e = engine_on(port2);
    keyed(&e, &key);
    *rows.lock().unwrap() = serde_json::json!([api_row(&e, &key, "recent", CMID, NEW, "2026-01-02T00:00:00Z")]);
    e.sync_channel(S, CH, None).await.unwrap();
    assert_eq!(e.with_store(|s| repo::messages(s.conn(), CH, 50)).unwrap().len(), 1);
    // The old pinned message exists only on the server.
    *rows.lock().unwrap() = serde_json::json!([api_row(&e, &key, "old one", "cmid-old", OLD, "2025-06-01T00:00:00Z")]);
    e.refresh_channel_pins(CH).await.unwrap();
    assert!(log.lock().unwrap().iter().any(|l| l.contains(&format!("ids={OLD}"))), "asked for exactly the message it does not hold");
    assert!(!log.lock().unwrap().iter().any(|l| l.contains(&format!("ids={NEW}"))) , "and not for the one it holds");
    let mut got = pinned_texts(&e);
    got.sort();
    assert_eq!(got, vec!["old one".to_owned(), "recent".to_owned()], "both pins show, the old one included");
}

#[tokio::test(flavor = "multi_thread")]
async fn pins_resolve_under_every_id_shape_and_unpin_removes_them() {
    let key = [4u8; 32];
    let log = Arc::new(Mutex::new(vec![]));
    let rows = Arc::new(Mutex::new(serde_json::json!([])));
    let pinned: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(vec![]));
    let (r2, p2) = (rows.clone(), pinned.clone());
    let port = serve(log.clone(), move |m, p| match (m, p) {
        ("GET", p) if p.contains("/saves") => (200, saves(&p2.lock().unwrap())),
        ("GET", p) if p.contains("/messages") => (200, r2.lock().unwrap().to_string()),
        _ => (200, "[]".into()),
    }).await;
    let e = engine_on(port);
    keyed(&e, &key);
    *rows.lock().unwrap() = serde_json::json!([api_row(&e, &key, "recent", CMID, NEW, "2026-01-02T00:00:00Z")]);
    e.sync_channel(S, CH, None).await.unwrap();
    // The stored row's own id is the content client_msg_id; its server id is tagged: all three shapes name it.
    let local = e.with_store(|s| repo::messages(s.conn(), CH, 50)).unwrap().pop().unwrap();
    assert_eq!(local.id, CMID);
    for shape in [NEW, CMID, local.id.as_str()] {
        assert_eq!(e.with_store(|s| repo::resolve_target(s.conn(), CH, shape)).unwrap().as_deref(), Some(CMID), "{shape}");
    }
    *pinned.lock().unwrap() = vec![NEW];
    e.refresh_channel_pins(CH).await.unwrap();
    assert_eq!(pinned_texts(&e), vec!["recent".to_owned()]);
    // Unpinned on another client: the next list no longer names it.
    pinned.lock().unwrap().clear();
    e.refresh_channel_pins(CH).await.unwrap();
    assert!(pinned_texts(&e).is_empty(), "an unpin made elsewhere removes it here");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_servers_pin_list_wins_even_over_a_timestamp_from_a_clock_that_ran_ahead() {
    let key = [5u8; 32];
    let log = Arc::new(Mutex::new(vec![]));
    let rows = Arc::new(Mutex::new(serde_json::json!([])));
    let pinned: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(vec![NEW]));
    let (r2, p2) = (rows.clone(), pinned.clone());
    let port = serve(log.clone(), move |m, p| match (m, p) {
        ("GET", p) if p.contains("/saves") => (200, saves(&p2.lock().unwrap())),
        ("GET", p) if p.contains("/messages") => (200, r2.lock().unwrap().to_string()),
        _ => (200, "[]".into()),
    }).await;
    let e = engine_on(port);
    keyed(&e, &key);
    *rows.lock().unwrap() = serde_json::json!([api_row(&e, &key, "recent", CMID, NEW, "2026-01-02T00:00:00Z")]);
    e.sync_channel(S, CH, None).await.unwrap();
    // A pin recorded with a timestamp far in the future (the phone's clock once ran ahead).
    e.with_store(|s| repo::apply_pin_op(s.conn(), CH, CMID, true, cl_net::api::now_ms() + 30 * 86_400_000)).unwrap();
    assert_eq!(pinned_texts(&e), vec!["recent".to_owned()]);
    pinned.lock().unwrap().clear();
    e.refresh_channel_pins(CH).await.unwrap();
    assert!(pinned_texts(&e).is_empty(), "the server unpinned it: the stale future timestamp must not keep it pinned");
    *pinned.lock().unwrap() = vec![NEW];
    e.refresh_channel_pins(CH).await.unwrap();
    assert_eq!(pinned_texts(&e), vec!["recent".to_owned()], "and a later pin shows again");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_purged_here_and_pinned_on_the_server_afterwards_comes_back() {
    let key = [6u8; 32];
    let log = Arc::new(Mutex::new(vec![]));
    let rows = Arc::new(Mutex::new(serde_json::json!([])));
    let (r2, ) = (rows.clone(), );
    let port = serve(log.clone(), move |m, p| match (m, p) {
        ("GET", p) if p.contains("/saves") => (200, saves(&[OLD])),
        ("GET", p) if p.contains("/messages") => (200, r2.lock().unwrap().to_string()),
        _ => (200, "[]".into()),
    }).await;
    let e = engine_on(port);
    keyed(&e, &key);
    *rows.lock().unwrap() = serde_json::json!([api_row(&e, &key, "old one", "cmid-old", OLD, "2025-06-01T00:00:00Z")]);
    // The retention sweep removed it earlier: tombstoned under both its ids.
    e.with_store(|s| { repo::mark_purged(s.conn(), CH, "cmid-old").unwrap(); repo::mark_purged(s.conn(), CH, OLD).unwrap(); });
    // A normal page sync keeps it out ...
    e.sync_channel(S, CH, None).await.unwrap();
    assert!(pinned_texts(&e).is_empty() && e.with_store(|s| repo::messages(s.conn(), CH, 50)).unwrap().is_empty());
    // ... but once the server lists it as pinned it is wanted again.
    e.refresh_channel_pins(CH).await.unwrap();
    assert_eq!(pinned_texts(&e), vec!["old one".to_owned()]);
    assert!(!e.with_store(|s| repo::is_purged(s.conn(), CH, "cmid-old")).unwrap(), "the tombstone is lifted");
}
