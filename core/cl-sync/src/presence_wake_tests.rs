//! presence-wake: a push wake must never announce the phone's owner as present.
//!
//! The server counts a phone as "online on mobile" from the first heartbeat that is `active:true` or has NO body, and a connection that
//! reports `presence:idle` while it counts shows as "away on mobile". These tests pin what the core sends (and does not send) when the app
//! is not on screen: a wake pass opens no socket, a socket that exists only beats `active:false`, an idle report is dropped, and "never
//! told" on a phone is background, not foreground.
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

use crate::engine::{Engine, EngineConfig};
use crate::key_pacing::tests::serve;

/// A WebSocket server that acks heartbeats and records every text frame it receives, with the number of connections it accepted.
struct Ws { url: String, frames: Arc<Mutex<Vec<String>>>, conns: Arc<AtomicU32> }

async fn ws_server() -> Ws {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/v1/ws", l.local_addr().unwrap());
    let frames: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(vec![]));
    let conns = Arc::new(AtomicU32::new(0));
    let (f2, c2) = (frames.clone(), conns.clone());
    tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = l.accept().await else { break };
            c2.fetch_add(1, Ordering::SeqCst);
            let f3 = f2.clone();
            tokio::spawn(async move {
                // Like the API since sec-server: select `cipherline.v1` when offered (header auth, sec-ws).
                use tokio_tungstenite::tungstenite::handshake::server::{Request, Response};
                let cb = |req: &Request, mut resp: Response| {
                    let offered = req.headers().get("sec-websocket-protocol").and_then(|v| v.to_str().ok()).unwrap_or("");
                    if offered.split(',').any(|x| x.trim() == "cipherline.v1") {
                        resp.headers_mut().insert("Sec-WebSocket-Protocol", "cipherline.v1".parse().unwrap());
                    }
                    Ok(resp)
                };
                let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, cb).await else { return };
                while let Some(Ok(m)) = ws.next().await {
                    if let Message::Text(t) = m {
                        let t = t.to_string();
                        if t.contains("presence:heartbeat") { let _ = ws.send(Message::text(json!({ "event": "presence:ack" }).to_string())).await; }
                        f3.lock().unwrap().push(t);
                    }
                }
            });
        }
    });
    Ws { url, frames, conns }
}

/// A signed-in phone engine (`platform: android`) whose HTTP goes to the recording fake and whose WebSocket goes to `ws`.
fn phone(http_port: u16, ws: &Ws) -> Arc<Engine> {
    let e = Engine::open(EngineConfig {
        db_path: None, db_key: [5; 32],
        api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{http_port}/v1"), ws_url: ws.url.clone(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "t".into(), media_dir: None,
    }).unwrap();
    e.ensure_identity().unwrap();
    e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
    e.with_store(|s| cl_store::repo::meta_set(s.conn(), crate::engine::keys::DEVICE_ID, "dev-1").unwrap());
    e.api.set_device_id(Some("dev-1".into()));
    e.set_runtime_handle(tokio::runtime::Handle::current());
    e
}

fn presence_frames(ws: &Ws) -> Vec<String> { ws.frames.lock().unwrap().iter().filter(|f| f.contains("\"presence:")).cloned().collect() }
fn beats(ws: &Ws) -> Vec<String> { ws.frames.lock().unwrap().iter().filter(|f| f.contains("presence:heartbeat")).cloned().collect() }
async fn until(ms: u64, mut done: impl FnMut() -> bool) -> bool {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < end { if done() { return true } tokio::time::sleep(Duration::from_millis(25)).await; }
    done()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cold_push_wake_pass_opens_no_socket_and_sends_no_presence() {
    // The Android cold path: the process is created by the push, `Core.open` + `handleWake`, nothing ever calls `start`.
    let ws = ws_server().await;
    let log = Arc::new(Mutex::new(vec![]));
    let e = phone(serve(log.clone(), |_, _, _| (200, "[]".into())).await, &ws);
    let _ = e.on_wake().await;
    assert!(log.lock().unwrap().iter().any(|l| l.contains("/messages")), "the wake really pulled: {:?}", log.lock().unwrap());
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(ws.conns.load(Ordering::SeqCst), 0, "a wake pass must not open the gateway");
    assert!(presence_frames(&ws).is_empty());
    // an idle report from a stale timer has no gateway to go to either (and, told background, is dropped before it)
    e.set_attention(Some(false));
    e.report_idle(true);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(ws.conns.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_exists_while_backgrounded_only_ever_beats_active_false_and_a_wake_adds_nothing() {
    let ws = ws_server().await;
    let log = Arc::new(Mutex::new(vec![]));
    let e = phone(serve(log.clone(), |_, _, _| (200, "[]".into())).await, &ws);
    e.set_attention(Some(false));          // the platform said "background" before any gateway existed
    e.start();
    assert!(until(3_000, || !beats(&ws).is_empty()).await, "the socket came up and beat");
    // a stale idle flag re-sent by the idle timer / the connect handler, and a wake pass, in the background
    e.report_idle(true);
    let _ = e.on_wake().await;
    e.nudge();                              // e.g. the network came back
    tokio::time::sleep(Duration::from_millis(700)).await;
    for b in beats(&ws) { assert!(b.contains("\"active\":false"), "background beat claims presence: {b}"); }
    let others: Vec<_> = presence_frames(&ws).into_iter().filter(|f| !f.contains("presence:heartbeat")).collect();
    assert!(others.is_empty(), "a background engine sent presence frames: {others:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_phone_engine_that_was_never_told_is_background_not_foreground() {
    let ws = ws_server().await;
    let e = phone(serve(Arc::new(Mutex::new(vec![])), |_, _, _| (200, "[]".into())).await, &ws);
    e.start();                              // a VoIP wake / a scene made in the background: nobody said "foreground"
    assert!(until(3_000, || !beats(&ws).is_empty()).await);
    let b = beats(&ws);
    assert!(b.iter().all(|f| f.contains("\"active\":false")), "{b:?}");
    assert!(!b.iter().any(|f| !f.contains("data")), "a bodiless beat is what the server reads as foreground: {b:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_foreground_is_what_makes_a_phone_visible_even_when_it_said_so_before_the_gateway_existed() {
    // control: the same engine, told foreground first (the order iOS can produce), beats active:true and may report idle.
    let ws = ws_server().await;
    let e = phone(serve(Arc::new(Mutex::new(vec![])), |_, _, _| (200, "[]".into())).await, &ws);
    e.set_attention(Some(true));
    e.start();
    assert!(until(3_000, || !beats(&ws).is_empty()).await);
    assert!(beats(&ws)[0].contains("\"active\":true"), "{:?}", beats(&ws));
    e.report_idle(true);
    assert!(until(2_000, || ws.frames.lock().unwrap().iter().any(|f| f.contains("presence:idle") && f.contains("true"))).await, "on screen an idle report is sent: {:?}", ws.frames.lock().unwrap());
    // and going to the background flips the very next beat
    e.set_attention(Some(false));
    assert!(until(2_000, || beats(&ws).last().is_some_and(|b| b.contains("\"active\":false"))).await, "{:?}", beats(&ws));
}
