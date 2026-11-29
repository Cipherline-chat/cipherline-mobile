//! ios-nse: two processes (the iPhone app and its Notification Service Extension) share one database and therefore one refresh token.
//! The server treats a reused refresh token as theft and revokes EVERY session of the user. These tests stand up a tiny fake auth server
//! and two `Api`s that share a "database" (the sink), and prove a rotated token is never presented again.
use super::*;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex as StdMutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Default)]
struct FakeAuth {
    /// The refresh token the server will rotate next, and the access token that is valid now.
    live_refresh: String,
    live_access: String,
    gen: u32,
    refreshes: u32,
    reuse: bool,
}

async fn serve(state: Arc<StdMutex<FakeAuth>>) -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = l.accept().await else { return };
            let st = state.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                // Read headers, then the body by Content-Length.
                let (head, body) = loop {
                    let n = sock.read(&mut tmp).await.unwrap_or(0);
                    if n == 0 { return; }
                    buf.extend_from_slice(&tmp[..n]);
                    if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..i]).to_string();
                        let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                        while buf.len() < i + 4 + len { let n = sock.read(&mut tmp).await.unwrap_or(0); if n == 0 { break; } buf.extend_from_slice(&tmp[..n]); }
                        break (head, String::from_utf8_lossy(&buf[i + 4..]).to_string());
                    }
                };
                let line = head.lines().next().unwrap_or_default().to_owned();
                let bearer = head.lines().find_map(|l| l.strip_prefix("authorization: Bearer ").or_else(|| l.strip_prefix("Authorization: Bearer "))).unwrap_or_default().to_owned();
                // A refresh takes a moment, so two concurrent refreshes really overlap.
                let (status, json) = if line.starts_with("POST /v1/auth/refresh") {
                    tokio::time::sleep(Duration::from_millis(150)).await;
                    let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
                    let presented = v["refresh_token"].as_str().unwrap_or_default().to_owned();
                    let mut s = st.lock().unwrap();
                    s.refreshes += 1;
                    if presented == s.live_refresh {
                        s.gen += 1;
                        s.live_refresh = format!("R{}", s.gen + 1);
                        s.live_access = format!("A{}", s.gen + 1);
                        (200, serde_json::json!({ "user_id": "u", "access_token": s.live_access, "refresh_token": s.live_refresh }).to_string())
                    } else {
                        s.reuse = true;
                        (401, r#"{"message":"Refresh token reuse detected"}"#.to_owned())
                    }
                } else {
                    let s = st.lock().unwrap();
                    if bearer == s.live_access { (200, "{}".to_owned()) } else { (401, r#"{"message":"expired"}"#.to_owned()) }
                };
                let resp = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{json}", json.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    format!("http://{addr}/v1")
}

/// The shared database: the persisted pair and the lease row.
#[derive(Default)]
struct SharedDb { pair: Option<TokenPair>, lease: Option<String> }

struct Sink { db: Arc<StdMutex<SharedDb>>, me: String, cross: bool, ended: AtomicU32 }

impl TokenSink for Sink {
    fn on_refreshed(&self, t: &TokenPair) { self.db.lock().unwrap().pair = Some(t.clone()); }
    fn on_session_ended(&self, _: &str) { self.ended.fetch_add(1, Ordering::SeqCst); }
    fn stored(&self) -> Option<Option<TokenPair>> { if self.cross { self.db.lock().unwrap().pair.clone().map(Some) } else { None } }
    fn try_lease(&self) -> bool {
        if !self.cross { return true; }
        let mut d = self.db.lock().unwrap();
        if d.lease.as_deref().is_none_or(|h| h == self.me) { d.lease = Some(self.me.clone()); true } else { false }
    }
    fn release_lease(&self) { let mut d = self.db.lock().unwrap(); if d.lease.as_deref() == Some(self.me.as_str()) { d.lease = None; } }
}

fn api(base: &str, db: &Arc<StdMutex<SharedDb>>, me: &str, cross: bool) -> (Arc<Api>, Arc<Sink>) {
    let a = Api::new(ApiConfig { base_url: base.into(), ws_url: base.replace("http", "ws"), app_version: "0.2.0".into(), platform: "ios".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] }).unwrap();
    let sink = Arc::new(Sink { db: db.clone(), me: me.into(), cross, ended: AtomicU32::new(0) });
    a.set_token_sink(sink.clone());
    a.set_tokens(db.lock().unwrap().pair.clone());
    (a, sink)
}

async fn setup(cross: bool) -> (Arc<StdMutex<FakeAuth>>, (Arc<Api>, Arc<Sink>), (Arc<Api>, Arc<Sink>)) {
    // The session's access token A1 has just expired: the server already knows only the refresh token R1.
    let st = Arc::new(StdMutex::new(FakeAuth { live_refresh: "R1".into(), live_access: "none-yet".into(), ..Default::default() }));
    let base = serve(st.clone()).await;
    let db = Arc::new(StdMutex::new(SharedDb { pair: Some(TokenPair { access: "A1".into(), refresh: "R1".into() }), lease: None }));
    let app = api(&base, &db, "app", cross);
    let nse = api(&base, &db, "nse", cross);
    (st, app, nse)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_processes_refreshing_at_once_never_reuse_the_refresh_token() {
    let (st, (app, app_sink), (nse, nse_sink)) = setup(true).await;
    let (a, b) = tokio::join!(app.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true), nse.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true));
    assert!(a.is_ok() && b.is_ok(), "both requests succeed: {a:?} {b:?}");
    let s = st.lock().unwrap();
    assert!(!s.reuse, "a rotated refresh token was presented again (the server would sign the user out everywhere)");
    assert_eq!(s.refreshes, 1, "one refresh for both processes");
    assert_eq!(app.tokens(), nse.tokens());
    assert_eq!(app_sink.ended.load(Ordering::SeqCst) + nse_sink.ended.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_process_with_a_stale_pair_adopts_the_one_the_other_process_stored() {
    let (st, (app, app_sink), (nse, _)) = setup(true).await;
    // The extension refreshes while the app is suspended (its memory still holds A1/R1).
    nse.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true).await.unwrap();
    assert_eq!(app.tokens().unwrap().refresh, "R1");
    // The app resumes: its A1 is refused, and it must take the stored pair, NOT refresh with R1.
    app.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true).await.unwrap();
    let s = st.lock().unwrap();
    assert!(!s.reuse);
    assert_eq!(s.refreshes, 1);
    assert_eq!(app.tokens().unwrap().refresh, "R2");
    assert_eq!(app_sink.ended.load(Ordering::SeqCst), 0);
}

/// Control: the same race with sinks that cannot see each other (the behaviour before ios-nse) DOES reuse the token, so the two tests
/// above would catch a regression.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn control_without_the_shared_store_the_token_is_reused() {
    let (st, (app, _), (nse, _)) = setup(false).await;
    nse.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true).await.unwrap();
    let _ = app.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true).await;
    assert!(st.lock().unwrap().reuse, "without the cross-process rule the stale process reuses R1");
}

/// A refresh whose caller is dropped (a wake pass cut off by its budget) still completes and persists the rotated pair.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dropped_caller_does_not_lose_the_rotated_pair() {
    let (st, (_, _), (nse, _)) = setup(true).await;
    let n2 = nse.clone();
    let req = tokio::spawn(async move { n2.request::<serde_json::Value>(Method::GET, "/x", None::<&()>, true).await });
    tokio::time::sleep(Duration::from_millis(60)).await; // the refresh request is on the wire (the fake answers after 150 ms)
    req.abort();
    for _ in 0..40 { if !nse.refresh_in_flight() && st.lock().unwrap().refreshes == 1 { break; } tokio::time::sleep(Duration::from_millis(25)).await; }
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(st.lock().unwrap().refreshes, 1);
    let stored = nse.sink.read().unwrap().clone().unwrap().stored().flatten().unwrap();
    assert_eq!(stored.refresh, "R2", "the rotated pair reached the store although the caller was dropped");
}
