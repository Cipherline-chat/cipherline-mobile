//! Per-account state that must not outlive a sign-out (daily-fixes #1).
//!
//! The engine lives as long as the process; an account's session does not. Everything held in
//! memory is reset here on sign-out / session end / re-sign-in and by the account-switch wipe
//! (`account_switch.rs`, the single path that also erases the disk).
use crate::engine::Engine;

/// Forget the process-wide in-memory state that belongs to the previous account: decoded remote images, GIF search terms and
/// thumbnails, the delivery log, key-serving ledgers (channel and device ids), the key-wait panes. Nothing of it is on disk;
/// on Android the process outlives a sign-out, so without this it would stay readable until the OS killed the app (L6).
/// A no-op under `cfg(test)`: tests run engines in parallel in one process and share these statics, so a sign-out in one
/// must not clear another's caches (the clearing itself is covered by `process_state_is_cleared_on_request`).
pub(crate) fn reset_process_state_on_session_end() {
    #[cfg(not(test))]
    reset_process_state();
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) fn reset_process_state() {
    crate::embeds::reset_cache();
    crate::embeds_send::reset();
    crate::embed_media_proxy::reset();
    crate::klipy::drop_caches();
    crate::diagnostics::clear_delivery();
    crate::key_serve::reset_ledgers();
    crate::key_wait_pane::reset_all();
}

impl Engine {
    /// Drop every piece of in-memory per-session state. Safe to call repeatedly.
    pub(crate) fn reset_session_state(&self) {
        self.rosters.lock().unwrap().clear();
        self.session_warn.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.skipped_shares.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.wanted_ids.lock().unwrap_or_else(|e| e.into_inner()).clear();
        self.media_locks.lock().unwrap().clear();
        self.presence.lock().unwrap().clear();
        *self.typing.lock().unwrap() = Default::default();
        self.receipts.lock().unwrap().clear();
        self.own_sync.reset();
        *self.calls.lock().unwrap() = crate::calls::CallsState::new();
        *self.send_limit.lock().unwrap() = Default::default();
        self.failed_reactions.lock().unwrap().clear();
        self.channel_cov.lock().unwrap().clear();
        self.achievements.reset();
        self.prefetch_reset();
        self.last_entitlement_refresh.store(0, std::sync::atomic::Ordering::Relaxed);
        self.last_foreground_sweep.store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{keys, EngineConfig};
    use cl_store::repo;

    fn engine() -> std::sync::Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None,
            db_key: [9; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap()
    }

    fn seed(e: &Engine, user: &str) {
        e.with_store(|s| {
            let c = s.conn();
            repo::meta_set(c, keys::USER_ID, user).unwrap();
            repo::meta_set(c, keys::IDENTITY_SEED, "seed").unwrap();
            repo::meta_set(c, keys::DEVICE_ID, "dev").unwrap();
            repo::meta_set(c, "servers_cache_v1", "[{\"x\":1}]").unwrap();
            repo::meta_set(c, "setting:theme", "dark").unwrap();
            repo::upsert_conversation(c, &repo::Conversation { id: "c1".into(), kind: "direct".into(), title: None, other_user_id: Some("u2".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap();
        });
    }

    #[test]
    fn reset_session_state_clears_every_in_memory_map() {
        let e = engine();
        e.rosters.lock().unwrap().insert("c".into(), (std::time::Instant::now(), vec![]));
        e.receipts.lock().unwrap().insert("c".into(), Default::default());
        e.media_locks.lock().unwrap().insert("m".into(), Default::default());
        e.failed_reactions.lock().unwrap().clear();
        e.channel_cov.lock().unwrap().insert("ch".into(), Default::default());
        e.last_entitlement_refresh.store(5, std::sync::atomic::Ordering::Relaxed);
        e.reset_session_state();
        assert!(e.rosters.lock().unwrap().is_empty());
        assert!(e.receipts.lock().unwrap().is_empty());
        assert!(e.media_locks.lock().unwrap().is_empty());
        assert!(e.channel_cov.lock().unwrap().is_empty());
        assert_eq!(e.last_entitlement_refresh.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn the_same_account_signing_in_again_keeps_its_keys_and_history() {
        let e = engine();
        seed(&e, "user-a");
        e.receipts.lock().unwrap().insert("c".into(), Default::default());
        let _ = e.finish_sign_in("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).await;
        e.with_store(|s| {
            let c = s.conn();
            assert_eq!(repo::meta_get(c, keys::IDENTITY_SEED).unwrap().as_deref(), Some("seed"));
            assert_eq!(repo::meta_get(c, keys::DEVICE_ID).unwrap().as_deref(), Some("dev"));
            assert_eq!(repo::conversations(c).unwrap().len(), 1);
        });
        assert!(e.receipts.lock().unwrap().is_empty(), "session state restarts clean");
    }

    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A tiny API: records "METHOD path [x-device-id]" per request; `revoke` is the status code for the revoke call.
    async fn serve(log: Arc<Mutex<Vec<String>>>, revoke: u16) -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { break };
                let log = log.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut first = head.lines().next().unwrap_or("").split(' ');
                    let (m, p) = (first.next().unwrap_or("").to_owned(), first.next().unwrap_or("").to_owned());
                    let has_dev = head.to_ascii_lowercase().contains("x-device-id");
                    log.lock().unwrap().push(format!("{m} {p}{}", if has_dev { " +dev" } else { "" }));
                    let code = if p.ends_with("/revoke") { revoke } else { 200 };
                    let body = "{}";
                    let _ = sock.write_all(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        port
    }

    fn engine_on(port: u16) -> Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [8; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        e.ensure_identity().unwrap();
        e.persist_session("user-a", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e.with_store(|s| {
            repo::meta_set(s.conn(), keys::DEVICE_ID, "dev-1").unwrap();
            repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: None, created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap();
        });
        e.api.set_device_id(Some("dev-1".into()));
        e
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn sign_out_revokes_this_device_before_it_logs_out_and_forgets_its_keys() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), 200).await);
        e.sign_out().await.unwrap();
        let l = log.lock().unwrap().clone();
        let rev = l.iter().position(|r| r.starts_with("POST /v1/devices/dev-1/revoke")).expect("revoke sent");
        let out = l.iter().position(|r| r.contains("logout")).expect("logout sent");
        assert!(rev < out, "{l:?}");
        assert!(!l[rev].contains("+dev"), "the self-revoke names no x-device-id (the API refuses that): {l:?}");
        e.with_store(|s| {
            assert_eq!(repo::meta_get(s.conn(), keys::DEVICE_ID).unwrap(), None);
            assert_eq!(repo::meta_get(s.conn(), keys::IDENTITY_SEED).unwrap(), None);
            assert_eq!(repo::meta_get(s.conn(), keys::ACCESS).unwrap(), None);
            assert_eq!(repo::meta_get(s.conn(), keys::USER_ID).unwrap().as_deref(), Some("user-a"), "same account signs back in without a dialog");
            assert_eq!(repo::conversations(s.conn()).unwrap().len(), 1, "history stays");
        });
        assert!(e.previous_account().is_some() && e.gate_account("user-a", crate::account_switch::PendingSwitch::Step(crate::engine::SignInStep::SignedIn)).is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_revoke_still_signs_out_and_keeps_the_device() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), 400).await);
        e.sign_out().await.unwrap();
        e.with_store(|s| {
            assert_eq!(repo::meta_get(s.conn(), keys::ACCESS).unwrap(), None);
            assert!(repo::meta_get(s.conn(), keys::DEVICE_ID).unwrap().is_some(), "device kept: the server still lists it");
        });
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn deleting_the_account_erases_the_phones_copy_too() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), 200).await);
        e.with_store(|s| repo::meta_set(s.conn(), "setting:attr.pending_ref_v1", "keepme").unwrap());
        e.delete_account("pw", None, None).await.unwrap();
        assert!(log.lock().unwrap().iter().any(|r| r.starts_with("DELETE /v1/auth/account")), "{:?}", log.lock().unwrap());
        e.with_store(|s| {
            assert_eq!(repo::meta_get(s.conn(), keys::IDENTITY_SEED).unwrap(), None, "the identity key is gone");
            assert_eq!(repo::meta_get(s.conn(), keys::DEVICE_ID).unwrap(), None);
            assert_eq!(repo::meta_get(s.conn(), keys::ACCESS).unwrap(), None);
            assert_eq!(repo::meta_get(s.conn(), keys::USER_ID).unwrap(), None, "no account is remembered");
            assert!(repo::conversations(s.conn()).unwrap().is_empty(), "decrypted history is gone");
            assert_eq!(repo::meta_get(s.conn(), "setting:attr.pending_ref_v1").unwrap().as_deref(), Some("keepme"), "only the install-level carry-over survives, as in an account switch");
        });
        assert!(!e.is_signed_in());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_refused_deletion_erases_nothing() {
        let e = engine_on(1); // nothing listens: the request fails
        assert!(e.delete_account("pw", None, None).await.is_err());
        e.with_store(|s| {
            assert!(repo::meta_get(s.conn(), keys::IDENTITY_SEED).unwrap().is_some());
            assert_eq!(repo::conversations(s.conn()).unwrap().len(), 1);
        });
        assert!(e.is_signed_in());
    }

    /// security-3 L-22: the unauthenticated version check is the one request that never carries the per-device id.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_version_check_carries_no_device_id() {
        let log = Arc::new(Mutex::new(vec![]));
        let e = engine_on(serve(log.clone(), 200).await);
        let _ = e.check_client_status("0.2.0", "android").await;
        let _ = e.my_profile().await;
        let l = log.lock().unwrap().clone();
        let status = l.iter().find(|r| r.contains("/client-status")).expect("status request sent");
        assert!(!status.contains("+dev"), "no x-device-id on the version check: {l:?}");
        let other = l.iter().find(|r| r.contains("/auth/") ).expect("an ordinary request was sent");
        assert!(other.contains("+dev"), "every other request still names the device: {l:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn offline_sign_out_completes() {
        let e = engine_on(1); // nothing listens
        let t = std::time::Instant::now();
        e.sign_out().await.unwrap();
        assert!(t.elapsed() < std::time::Duration::from_secs(20));
        e.with_store(|s| assert_eq!(repo::meta_get(s.conn(), keys::ACCESS).unwrap(), None));
        assert!(!e.is_signed_in());
    }
}
