//! Membership changes made on ANOTHER device of this account (leaving a group, being removed,
//! a DM closing) and how this phone hears about them.
//!
//! The API pushes nothing to the leaver's own other devices when a group is left (`leaveGroup`
//! only tells the members who remain), so the one source of truth is `GET /conversations`. The
//! phone re-reads it (`Engine::sync_conversations`, which drops chats the server no longer lists)
//! at every moment a stale list could bite: the app coming to the foreground, a send the server
//! refused as "not a member", and the live events that DO exist (`group:updated`,
//! `group:member_added`, `friend:removed`, the reconnect).
use std::sync::atomic::{AtomicI64, Ordering};

use cl_store::repo;

use crate::engine::{Engine, EngineEvent};

/// At most one foreground reconcile per this many ms (the app flips foreground often).
const MIN_GAP_MS: i64 = 8_000;
static LAST_RECONCILE_MS: AtomicI64 = AtomicI64::new(0);
/// While the app is on screen the list is re-read this often: leaving a group on another device of
/// the account sends this phone nothing (the API only tells the members who stay), so a quiet
/// re-read is how an open thread learns it was left. One small GET; stops the moment the app leaves the screen.
const FOREGROUND_POLL_MS: u64 = 30_000;
static POLL_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Engine {
    /// A chat is gone from the server's list: forget everything the core kept in memory or in
    /// settings for it (the rows themselves were deleted by `delete_conversation`).
    pub(crate) fn forget_conversation_local(&self, conversation_id: &str) {
        self.rosters.lock().unwrap().remove(conversation_id);
        self.forget_decrypt_counts(conversation_id);
        self.receipts.lock().unwrap().remove(conversation_id);
        let _ = self.with_store(|s| cl_store::drafts::remove(s.conn(), conversation_id));
        let _ = self.set_setting(&format!("notif.chat.{conversation_id}"), None);
        self.emit(EngineEvent::MessagesChanged(vec![conversation_id.to_owned()]));
    }

    /// Re-read the conversation list now, but not more often than every few seconds. Used when the
    /// app comes to the foreground.
    pub(crate) fn reconcile_conversations_soon(&self) {
        let now = cl_net::api::now_ms();
        let last = LAST_RECONCILE_MS.load(Ordering::Relaxed);
        if now - last < MIN_GAP_MS { return; }
        LAST_RECONCILE_MS.store(now, Ordering::Relaxed);
        let e = self.arc();
        tokio::spawn(async move { let _ = e.sync_conversations().await; });
    }

    /// Foreground ⇄ background (`set_attention`): start / stop the quiet re-read loop.
    pub(crate) fn reconcile_poll(&self, foreground: bool) {
        let gen = POLL_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        if !foreground { return; }
        let Some(handle) = self.own_rt() else { return };
        let e = self.arc();
        handle.spawn(async move {
            let mut round = 0u32;
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(FOREGROUND_POLL_MS)).await;
                if POLL_GEN.load(Ordering::SeqCst) != gen { break; }
                if e.user_id().is_none() { continue; }
                round += 1;
                // Channels: the server's per-channel state against ours (delivery_reconcile.rs). One request per server; a very
                // large account is read every third round so the 300/min budget stays clear.
                let every = if e.servers().map_or(0, |s| s.len()) > 40 { 3 } else { 1 };
                if round % every == 0 { let e2 = e.clone(); tokio::spawn(async move { e2.reconcile_delivery("tick").await; }); }
                let _ = e.sync_conversations().await;
            }
        });
    }

    /// A DM / group send the server definitely refused (not retried): the likeliest cause is that
    /// this account is no longer in the chat, so re-read the list at once (never throttled).
    pub(crate) fn reconcile_after_refusal(&self, e: &cl_net::NetError) {
        if matches!(e, cl_net::NetError::Api { status: 401 | 403 | 404 | 410, .. }) {
            let eng = self.arc();
            tokio::spawn(async move { let _ = eng.sync_conversations().await; });
        }
    }

    /// Whether this chat is still on the phone (UI: close an open thread whose chat was removed).
    pub fn conversation_exists(&self, conversation_id: &str) -> bool {
        self.with_read(|s| repo::conversation_type(s.conn(), conversation_id)).ok().flatten().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{keys, EngineConfig};
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A one-route server: `GET /v1/conversations` answers whatever is in `body`.
    async fn serve(body: Arc<Mutex<String>>) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { break };
                let body = body.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let _ = s.read(&mut buf).await;
                    let b = body.lock().unwrap().clone();
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}", b.len()).as_bytes()).await;
                });
            }
        });
        port
    }

    #[test]
    fn a_server_left_on_another_device_leaves_the_rail_and_its_caches() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let sv = |id: &str| serde_json::json!({ "server_id": id, "name": id, "owner_user_id": "x" });
            let body = Arc::new(Mutex::new(serde_json::json!([sv("s1"), sv("s2")]).to_string()));
            let port = serve(body.clone()).await;
            let e = engine(port);
            e.refresh_servers().await.unwrap();
            e.cache_put_pub("server_layout_v1:s1", &crate::servers::ServerLayout::default()).unwrap();
            assert_eq!(e.servers().unwrap().len(), 2);
            // Left s1 on another device: the API's `server:updated` makes this device re-read GET /servers.
            *body.lock().unwrap() = serde_json::json!([sv("s2")]).to_string();
            e.refresh_servers().await.unwrap();
            let ids: Vec<String> = e.servers().unwrap().into_iter().map(|s| s.server_id).collect();
            assert_eq!(ids, vec!["s2".to_string()]);
            assert!(e.server_layout("s1").is_none(), "its cached layout went with it");
            // Left the LAST one: an empty answer is believed for servers (the cache is cheap to refill).
            *body.lock().unwrap() = "[]".into();
            e.refresh_servers().await.unwrap();
            assert!(e.servers().unwrap().is_empty());
        });
    }

    fn conv(id: &str, kind: &str) -> serde_json::Value {
        serde_json::json!({ "conversation_id": id, "type": kind, "title": id, "created_at": "2026-01-01T00:00:00.000Z", "other_user_id": null })
    }

    fn engine(port: u16) -> Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [8; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap();
        e.with_store(|s| repo::meta_set(s.conn(), keys::USER_ID, "me").unwrap());
        e.persist_session("me", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e
    }

    #[test]
    fn a_chat_left_on_another_device_is_dropped_with_its_history_and_the_rest_stay() {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let body = Arc::new(Mutex::new(serde_json::json!([conv("g1", "group"), conv("g2", "group"), conv("d1", "dm")]).to_string()));
            let port = serve(body.clone()).await;
            let e = engine(port);
            assert!(e.sync_conversations().await.unwrap().is_empty(), "first read: nothing to drop");
            e.with_store(|s| s.conn().execute("INSERT INTO messages (id, conversation_id, author_user_id, kind, content_json, body_text, sent_at, order_at, status, deleted, placeholder) VALUES ('m1', 'g1', 'u', 'text', '{}', 'hi', '2026-01-02T00:00:00.000Z', '2026-01-02T00:00:00.000Z', 'received', 0, 0)", []).unwrap());
            assert_eq!(e.unread_count("g1"), 1);
            // The same account leaves g1 on another device: the server stops listing it.
            *body.lock().unwrap() = serde_json::json!([conv("g2", "group"), conv("d1", "dm")]).to_string();
            let mut rx = e.subscribe();
            assert_eq!(e.sync_conversations().await.unwrap(), vec!["g1".to_string()]);
            assert!(!e.conversation_exists("g1"));
            assert!(e.conversation_exists("g2") && e.conversation_exists("d1"));
            assert_eq!(e.unread_count("g1"), 0, "its unread count is gone with it");
            assert!(!e.chat_has_history("g1"));
            let mut saw = false;
            while let Ok(ev) = rx.try_recv() { if matches!(ev, EngineEvent::ConversationsChanged) { saw = true; } }
            assert!(saw, "the UI is told the list changed");
            // Negative control: an EMPTY answer (a server hiccup) must not wipe the phone.
            *body.lock().unwrap() = "[]".into();
            assert!(e.sync_conversations().await.unwrap().is_empty());
            assert!(e.conversation_exists("g2") && e.conversation_exists("d1"), "an empty list never prunes");
            // Being ADDED on another device / by someone else shows up too.
            *body.lock().unwrap() = serde_json::json!([conv("g2", "group"), conv("d1", "dm"), conv("g3", "group")]).to_string();
            e.sync_conversations().await.unwrap();
            assert!(e.conversation_exists("g3"));
        });
    }
}
