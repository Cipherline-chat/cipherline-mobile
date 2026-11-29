//! The first-run "bring your history over" offer on a freshly signed-in device.
//!
//! What is left of the old server-relayed history sync (the devices "history request" route,
//! `device:history_request` / `device:approved` / `device:history_declined`, the desktop "Transfer
//! data" QR claim): ONLY the question of whether to offer it. The offer itself now starts the
//! own-device LAN transfer (contract section 7, `near/own.rs`): pick one of your other devices, that
//! device asks its owner, the history moves over pinned TLS on the local network. There is no
//! fallback to the server-relayed path: this core no longer sends a history request, and the old
//! gateway events are ignored (engine.rs), so an old client asking this device for its history
//! gets no prompt and no answer.
use cl_net::reqwest::Method;
use cl_store::repo;
use serde_json::Value;

use crate::engine::Engine;

/// What a scanned `cipherline://xfer/1?..` code (an older desktop's "Transfer data" QR) tells the person.
/// The code is recognised only to say this; scanning it sends nothing.
pub const RETIRED_XFER_CODE: &str = "That transfer code is from an older version of Cipherline. To bring your history over, open Settings › Storage › Transfer from another device on this phone, with both devices on the same Wi‑Fi.";

/// Kept from the old flow so a person who already said "Start fresh" is not asked again.
pub(crate) const DISMISSED_KEY: &str = "history_prompt_dismissed";

/// When this install signed in (ms), written by `persist_session` BEFORE the first sync can store anything.
pub(crate) const SIGNED_IN_AT_KEY: &str = "history_offer_signed_in_at";

/// A row dated less than this before the sign-in still counts as arrived-after (a sender's clock running behind): a fresh device
/// receives only what was sent to it after it registered, so anything older came from a transfer or a restore.
pub const SIGN_IN_SKEW_MS: i64 = 5 * 60_000;

impl Engine {
    /// Desktop only offers history to a device with none. signin-transfer: "none" is judged on what a transfer or a backup would
    /// bring, as of the sign-in. The apps ask while the first sync is already running, and on an existing account that sync fills the
    /// store within seconds (server channel pages, system rows, a DM or a self-fan-out from the other device that arrived after this
    /// device registered): the old "any stored message" check then answered "has history" and the offer never came.
    pub fn has_local_history(&self) -> bool {
        let since = self.with_read(|s| repo::meta_get(s.conn(), SIGNED_IN_AT_KEY)).ok().flatten().and_then(|v| v.parse::<i64>().ok());
        let before = since.map(|ms| cl_crypto::time::to_iso(ms - SIGN_IN_SKEW_MS));
        self.with_read(|s| repo::has_conversation_history(s.conn(), before.as_deref())).unwrap_or(true)
    }

    /// Whether to offer "Bring your history over" after sign-in: this device has no history, the
    /// person has not dismissed the offer, and the account lists another device to ask. Any
    /// failure = no offer (Settings › Storage › "Transfer from another device" is always there).
    pub async fn history_prompt_needed(&self) -> bool {
        if self.has_local_history() || self.with_read(|s| repo::meta_get(s.conn(), DISMISSED_KEY)).ok().flatten().is_some() {
            return false;
        }
        let Ok(list) = self.api.request::<Value>(Method::GET, "/devices", None::<&()>, true).await else { return false };
        let mine = self.device_id();
        list.as_array().into_iter().flatten().any(|d| {
            d.get("device_id").and_then(Value::as_str).is_some_and(|id| !id.is_empty() && Some(id) != mine.as_deref())
        })
    }

    /// "Start fresh" / closing the offer: do not offer again on this device.
    pub fn dismiss_history_prompt(&self) {
        let _ = self.with_store(|s| repo::meta_set(s.conn(), DISMISSED_KEY, "1"));
    }
}

#[cfg(test)]
mod tests {
    use crate::engine::{keys as k, Engine, EngineConfig};
    use cl_net::{ApiConfig, GatewayEvent, TokenPair};
    use cl_store::repo;
    use serde_json::{json, Value};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const USER: &str = "aaaaaaaa-0000-0000-0000-000000000001";
    const ME: &str = "aaaaaaaa-0000-0000-0000-00000000000b";
    const OTHER: &str = "aaaaaaaa-0000-0000-0000-00000000000a";

    #[derive(Default)]
    struct Fake {
        devices: Vec<Value>,
        /// Every request the core made, as "METHOD /path".
        seen: Vec<String>,
    }
    type Shared = Arc<Mutex<Fake>>;

    async fn serve(state: Shared) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { break };
                let st = state.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    loop {
                        let head_end = loop {
                            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") { break i + 4; }
                            let mut tmp = [0u8; 8192];
                            match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                        };
                        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
                        let mut lines = head.lines();
                        let mut rl = lines.next().unwrap().split(' ');
                        let (method, path) = (rl.next().unwrap().to_owned(), rl.next().unwrap().to_owned());
                        let len = lines.filter_map(|l| l.split_once(':')).find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.trim().parse::<usize>().ok()).unwrap_or(0);
                        while buf.len() < head_end + len {
                            let mut tmp = [0u8; 8192];
                            match sock.read(&mut tmp).await { Ok(0) | Err(_) => return, Ok(n) => buf.extend_from_slice(&tmp[..n]) }
                        }
                        buf.drain(..head_end + len);
                        let p = path.split('?').next().unwrap_or("").trim_start_matches("/v1").to_owned();
                        let (code, text) = {
                            let mut f = st.lock().unwrap();
                            f.seen.push(format!("{method} {p}"));
                            match (method.as_str(), p.as_str()) {
                                ("GET", "/devices") => (200, Value::Array(f.devices.clone()).to_string()),
                                _ => (404, json!({ "message": "no route" }).to_string()),
                            }
                        };
                        let resp = format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{text}", text.len());
                        if sock.write_all(resp.as_bytes()).await.is_err() { return; }
                    }
                });
            }
        });
        port
    }

    fn engine(port: u16) -> Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [4; 32],
            api: ApiConfig {
                base_url: format!("http://127.0.0.1:{port}/v1"),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "phone".into(),
            media_dir: None,
        })
        .unwrap();
        e.with_store(|s| {
            repo::meta_set(s.conn(), k::USER_ID, USER).unwrap();
            repo::meta_set(s.conn(), k::DEVICE_ID, ME).unwrap();
        });
        e.api.set_tokens(Some(TokenPair { access: "t".into(), refresh: "r".into() }));
        e.api.set_device_id(Some(ME.into()));
        e
    }

    fn dev(id: &str) -> Value { json!({ "device_id": id, "device_name": id, "platform": "windows" }) }

    #[tokio::test]
    async fn the_offer_needs_an_empty_device_another_device_and_no_dismissal() {
        let fake: Shared = Default::default();
        let e = engine(serve(fake.clone()).await);
        // Only this device: nothing to bring history from.
        fake.lock().unwrap().devices = vec![dev(ME)];
        assert!(!e.history_prompt_needed().await);
        // Another device listed: offer.
        fake.lock().unwrap().devices = vec![dev(ME), dev(OTHER)];
        assert!(e.history_prompt_needed().await);
        // "Start fresh" sticks.
        e.dismiss_history_prompt();
        assert!(!e.history_prompt_needed().await);
        // A device that already has history is never asked (no request either).
        let fake2: Shared = Default::default();
        fake2.lock().unwrap().devices = vec![dev(ME), dev(OTHER)];
        let e2 = engine(serve(fake2.clone()).await);
        e2.with_store(|s| {
            repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: Some("u".into()), created_at: "2026-11-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap();
            repo::insert_message(s.conn(), &repo::Message {
                id: "m".into(), conversation_id: "c".into(), author_user_id: Some("u".into()), author_device_id: Some("d".into()), kind: "text".into(),
                content_json: json!({ "type": "text", "text": "hi" }).to_string(), body_text: Some("hi".into()), sent_at: "2026-11-02T10:00:00.000Z".into(),
                order_at: "2026-11-02T10:00:00.000Z".into(), status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
            }).unwrap();
        });
        assert!(!e2.history_prompt_needed().await);
        assert!(fake2.lock().unwrap().seen.is_empty(), "{:?}", fake2.lock().unwrap().seen);
        // The only call the offer ever makes is the device list.
        assert!(fake.lock().unwrap().seen.iter().all(|r| r == "GET /devices"), "{:?}", fake.lock().unwrap().seen);
    }

    fn row(conv: &str, id: &str, at_ms: i64) -> repo::Message {
        let at = cl_crypto::time::to_iso(at_ms);
        repo::Message {
            id: id.into(), conversation_id: conv.into(), author_user_id: Some("u".into()), author_device_id: Some("d".into()), kind: "text".into(),
            content_json: json!({ "type": "text", "text": "hi" }).to_string(), body_text: Some("hi".into()), sent_at: at.clone(),
            order_at: at, status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }
    }
    fn dm(e: &Engine, id: &str) {
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: id.into(), kind: "dm".into(), title: None, other_user_id: Some("u".into()), created_at: "2026-11-01T00:00:00.000Z".into(), last_order_at: None, hidden_at: None }).unwrap());
    }

    /// Owner bug (Android 3309, 2026-11-29): signed into an existing account on a fresh install, no "Bring your history over?". The
    /// apps ask while the first sync runs; within seconds it had stored server channel pages and a DM that arrived after this device
    /// registered, and "any message stored" answered "has history". Judged as of the sign-in, the offer stays.
    #[tokio::test]
    async fn existing_account_new_device_is_offered_the_transfer_even_after_the_first_sync_stored_rows() {
        let fake: Shared = Default::default();
        fake.lock().unwrap().devices = vec![dev(ME), dev(OTHER)];
        let e = engine(serve(fake.clone()).await);
        let signed_in = cl_net::api::now_ms() - 30_000;
        e.with_store(|s| repo::meta_set(s.conn(), super::SIGNED_IN_AT_KEY, &signed_in.to_string()).unwrap());
        assert!(e.history_prompt_needed().await, "empty device, another device listed");
        // The first sync: a server channel's newest page (old rows: channels are not conversations) ...
        e.with_store(|s| repo::insert_message(s.conn(), &row("22222222-0000-0000-0000-0000000000c1", "ch-old", signed_in - 3 * 86_400_000)).unwrap());
        // ... and a DM that arrived after the sign-in (its sender's clock a minute behind).
        dm(&e, "c-live");
        e.with_store(|s| repo::insert_message(s.conn(), &row("c-live", "dm-live", signed_in - 60_000)).unwrap());
        assert!(e.with_read(|s| repo::has_any_message(s.conn())).unwrap(), "the old check would have said 'has history' here");
        assert!(!e.has_local_history());
        assert!(e.history_prompt_needed().await, "the offer must survive the first sync");
        // A transfer / restore brought real history (older than the sign-in): no offer any more.
        dm(&e, "c-old");
        e.with_store(|s| repo::insert_message(s.conn(), &row("c-old", "dm-old", signed_in - 86_400_000)).unwrap());
        assert!(e.has_local_history());
        assert!(!e.history_prompt_needed().await);
    }

    /// A new account (or an account with no other device): nothing to bring over, so no offer, however empty this device is.
    #[tokio::test]
    async fn a_new_account_with_only_this_device_is_not_offered_the_transfer() {
        let fake: Shared = Default::default();
        fake.lock().unwrap().devices = vec![dev(ME)];
        let e = engine(serve(fake.clone()).await);
        e.with_store(|s| repo::meta_set(s.conn(), super::SIGNED_IN_AT_KEY, &cl_net::api::now_ms().to_string()).unwrap());
        assert!(!e.has_local_history());
        assert!(!e.history_prompt_needed().await);
        // The device list failing is "no offer" too (Settings › Storage keeps the way in).
        fake.lock().unwrap().devices = vec![];
        assert!(!e.history_prompt_needed().await);
    }

    /// The sign-in writes the moment before anything can be synced, and a sign-in that cannot register its device leaves it behind
    /// no more than its tokens.
    #[tokio::test]
    async fn persist_session_records_the_sign_in_moment() {
        let e = engine(serve(Default::default()).await);
        let before = cl_net::api::now_ms();
        e.persist_session(USER, TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        let at: i64 = e.with_read(|s| repo::meta_get(s.conn(), super::SIGNED_IN_AT_KEY)).unwrap().unwrap().parse().unwrap();
        assert!(at >= before && at <= cl_net::api::now_ms());
    }

    /// An OLD client (or a forged frame) still sends the retired server-relayed events. This device
    /// shows no prompt, raises no event, calls no route and keeps no state for them, whatever they carry.
    #[tokio::test]
    async fn the_retired_history_events_are_ignored_without_a_prompt_or_a_request() {
        let fake: Shared = Default::default();
        let e = engine(serve(fake.clone()).await);
        let mut rx = e.subscribe();
        let frames = [
            ("device:history_request", json!({ "device_id": OTHER, "device_name": "Old laptop", "platform": "windows", "capability_sig_b64": "AAAA", "capability_ts": 1 })),
            ("device:history_request", json!({ "device_id": OTHER, "target_device_id": ME })),
            ("device:approved", json!({ "device_id": ME, "transfer_key_b64": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=" })),
            ("device:approved", json!({ "device_id": ME, "wrapped_transfer_key_b64": "AAAA", "request_ts": 1 })),
            ("device:history_declined", json!({ "device_id": ME, "reason": "declined" })),
        ];
        for (name, data) in frames {
            e.on_gateway_event(GatewayEvent::Event { name: name.into(), data });
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let mut got = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            got.push(format!("{ev:?}"));
        }
        assert!(got.is_empty(), "the retired events raised {got:?}");
        assert!(fake.lock().unwrap().seen.is_empty(), "the retired events made requests: {:?}", fake.lock().unwrap().seen);
        // Nothing was imported either.
        assert!(!e.has_local_history());
    }

    /// The retired routes are gone from the core and the FFI: nothing can call them by accident.
    #[test]
    fn no_core_source_names_a_retired_history_route() {
        let retired = [
            ["/devices/", "history-request"].concat(),
            ["deliver", "-history"].concat(),
            ["decline", "-history"].concat(),
            ["/link/", "transfers/"].concat(),
            ["respond_history", "_request"].concat(),
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut hits = Vec::new();
        for dir in ["cl-sync/src", "cl-ffi/src", "cl-net/src", "../tools/cl-cli/src"] {
            let mut stack = vec![root.join(dir)];
            while let Some(d) = stack.pop() {
                for ent in std::fs::read_dir(&d).unwrap_or_else(|e| panic!("{}: {e}", d.display())) {
                    let p = ent.unwrap().path();
                    if p.is_dir() { stack.push(p); continue; }
                    if p.extension().and_then(|x| x.to_str()) != Some("rs") { continue; }
                    let text = std::fs::read_to_string(&p).unwrap();
                    for r in &retired {
                        if text.contains(r.as_str()) { hits.push(format!("{} names {r}", p.display())); }
                    }
                }
            }
        }
        assert!(hits.is_empty(), "{hits:#?}");
    }
}
