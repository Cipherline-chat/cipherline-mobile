//! Account settings, from desktop's Settings panes: Security & devices (DevicesPane), Profile
//! (PATCH /auth/profile), Danger Zone (sign out, delete account).
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::{keys, Engine, EngineEvent};
use crate::{Result, SyncError};

#[derive(Clone, Debug)]
pub struct DeviceInfo {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub created_at: Option<String>,
    pub last_seen_at: Option<String>,
    pub last_active_on: Option<String>,
    pub current: bool,
}

impl Engine {
    /// Desktop DangerPane "Sign out": the session is revoked server-side and the tokens are
    /// cleared; this device's keys and history stay in its encrypted store, so signing back in
    /// needs no new pairing.
    pub async fn sign_out(&self) -> Result<()> {
        self.stop();
        self.reset_session_state();
        crate::session_reset::reset_process_state_on_session_end();
        // A signed-out phone must stop being woken for this account.
        let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.clear_push_token()).await;
        // Remove THIS phone from the account's device list while the session is still valid, then end the session.
        // Never traps the user: offline / refused (e.g. the only device) just signs out locally and keeps the device.
        if self.revoke_own_device().await {
            // The server forgot this device: the next sign-in (same account, no dialog) registers a fresh one with
            // fresh keys. Local history is plaintext in the encrypted store and stays readable.
            let _ = self.forget_device_identity();
        }
        if let Some(t) = self.api.tokens() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(5), self.api.logout(&t.refresh)).await;
        }
        self.api.set_tokens(None);
        self.with_store(|s| -> cl_store::Result<()> {
            repo::meta_delete(s.conn(), keys::ACCESS)?;
            repo::meta_delete(s.conn(), keys::REFRESH)
        })?;
        self.emit(EngineEvent::SessionEnded("Signed out.".into()));
        Ok(())
    }

    /// `POST /devices/:id/revoke` on this phone itself. The API refuses a self-revoke when the request names the same
    /// device in `x-device-id`, so the header is left off for this one call (the account-portal form: the JWT proves
    /// ownership). Short timeout; true only when the server said yes.
    pub(crate) async fn revoke_own_device(&self) -> bool {
        let Some(mine) = self.device_id() else { return false };
        if self.api.tokens().is_none() { return false; }
        self.api.set_device_id(None);
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(6),
            self.api.request::<Value>(cl_net::reqwest::Method::POST, &format!("/devices/{mine}/revoke"), Some(&json!({})), true),
        ).await;
        self.api.set_device_id(Some(mine));
        matches!(r, Ok(Ok(_)))
    }

    /// How many devices the account has (this one included); None when it cannot be asked (offline).
    pub async fn device_count(&self) -> Option<u32> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/devices", None::<&()>, true).await.ok()?;
        Some(v.as_array()?.len() as u32)
    }

    pub async fn devices(&self) -> Result<Vec<DeviceInfo>> {
        let mine = self.device_id().unwrap_or_default();
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/devices", None::<&()>, true).await?;
        let st = |d: &Value, k: &str| d.get(k).and_then(Value::as_str).map(str::to_owned);
        let listed: Vec<String> = v.as_array().into_iter().flatten().filter_map(|d| st(d, "device_id")).collect();
        self.note_own_devices(&listed);
        Ok(v.as_array().into_iter().flatten().filter_map(|d| {
            let id = st(d, "device_id")?;
            Some(DeviceInfo {
                current: id == mine,
                device_id: id,
                device_name: st(d, "device_name").unwrap_or_else(|| "Unknown device".into()),
                platform: st(d, "platform").unwrap_or_else(|| "unknown".into()),
                created_at: st(d, "created_at"),
                last_seen_at: st(d, "last_seen_at"),
                last_active_on: st(d, "last_active_on"),
            })
        }).collect())
    }

    /// "Remove this device?" — signed out immediately; pending messages for it are deleted.
    pub async fn revoke_device(&self, device_id: &str) -> Result<()> {
        if Some(device_id) == self.device_id().as_deref() {
            return Err(SyncError::State("Use Sign out for this device.".into()));
        }
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, &format!("/devices/{device_id}/revoke"), Some(&json!({})), true).await?;
        Ok(())
    }

    /// "Sign out everywhere else" — returns how many devices were signed out.
    pub async fn revoke_other_devices(&self) -> Result<u32> {
        let v: Value = self.api.request(cl_net::reqwest::Method::POST, "/devices/revoke-others", Some(&json!({})), true).await?;
        Ok(v.get("revoked").and_then(Value::as_u64).unwrap_or(0) as u32)
    }

    /// The signed-in user's profile basics from `/auth/me`: (username, tag, bio).
    pub async fn my_profile(&self) -> Result<(String, Option<String>, Option<String>)> {
        // Patient (own_me.rs): a fresh account's burst of /auth/me reads or a network blip retries before Settings → Profile shows an error.
        let me: Value = self.auth_me_patient().await?;
        let username = me.get("username").and_then(Value::as_str).unwrap_or_default().to_owned();
        if !username.is_empty() {
            let _ = self.with_store(|s| repo::meta_set(s.conn(), crate::account_switch::ACCOUNT_USERNAME, &username));
        }
        let tag = me.get("discriminator").and_then(Value::as_u64).map(|d| format!("{username}#{:04}", d.min(9999)));
        Ok((username, tag, me.get("bio").and_then(Value::as_str).map(str::to_owned)))
    }

    /// Desktop ProfilePane save (`PATCH /auth/profile`) for the fields this app edits.
    pub async fn update_profile(&self, username: Option<&str>, bio: Option<&str>) -> Result<()> {
        let mut body = json!({});
        if let Some(u) = username { body["username"] = u.trim().into(); }
        if let Some(b) = bio { body["bio"] = b.into(); }
        let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, "/auth/profile", Some(&body), true).await?;
        let _ = self.sync_me().await;
        Ok(())
    }

    /// Whether the account has an authenticator app (decides the deletion confirmation).
    pub async fn totp_enabled(&self) -> Result<bool> {
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, "/auth/2fa/totp/status", None::<&()>, true).await?;
        Ok(v.get("enabled").and_then(Value::as_bool) == Some(true))
    }

    pub async fn send_deletion_code(&self) -> Result<()> {
        let _: Value = self.api.request(cl_net::reqwest::Method::POST, "/auth/account/deletion-code", Some(&json!({})), true).await?;
        Ok(())
    }

    /// Desktop "Delete account": password plus an authenticator or emailed code. Permanent.
    pub async fn delete_account(&self, password: &str, totp_code: Option<&str>, email_code: Option<&str>) -> Result<()> {
        let mut body = json!({ "password": password });
        if let Some(t) = totp_code.filter(|t| !t.is_empty()) { body["totp_code"] = t.into(); }
        if let Some(e) = email_code.filter(|e| !e.is_empty()) { body["email_code"] = e.into(); }
        let _: Value = self.api.request(cl_net::reqwest::Method::DELETE, "/auth/account", Some(&body), true).await?;
        self.stop();
        self.reset_session_state();
        crate::session_reset::reset_process_state_on_session_end();
        self.api.set_tokens(None);
        // The account no longer exists, so nothing on this phone belongs to anyone any more: erase the decrypted history, the identity
        // key, the sign-in and the media cache now (the same erase an account switch does), not just the tokens (security-3 P-08). A
        // failed erase still drops the sign-in, and the platform layer scrubs its own leftovers either way.
        if self.wipe_local().is_err() {
            let _ = self.with_store(|s| -> cl_store::Result<()> {
                repo::meta_delete(s.conn(), keys::ACCESS)?;
                repo::meta_delete(s.conn(), keys::REFRESH)
            });
        }
        self.emit(EngineEvent::SessionEnded("Your account was deleted.".into()));
        Ok(())
    }
}

/// Desktop usePrivacySettings: all default ON.
pub const PREF_READ_RECEIPTS: &str = "read_receipts";
pub const PREF_ALLOW_FRIEND_REQUESTS: &str = "allow_friend_requests";
pub const PREF_SHOW_MOBILE_PRESENCE: &str = "show_mobile_presence";

impl Engine {
    pub fn pref(&self, key: &str) -> bool {
        self.with_read(|s| repo::meta_get(s.conn(), &format!("pref:{key}"))).ok().flatten().map(|v| v == "1").unwrap_or(true)
    }

    /// Store a privacy preference; the ones the server enforces are also PATCHed to the profile.
    pub async fn set_pref(&self, key: &str, on: bool) -> Result<()> {
        self.with_store(|s| repo::meta_set(s.conn(), &format!("pref:{key}"), if on { "1" } else { "0" }))?;
        if key == PREF_ALLOW_FRIEND_REQUESTS || key == PREF_SHOW_MOBILE_PRESENCE {
            let _: Value = self.api.request(cl_net::reqwest::Method::PATCH, "/auth/profile", Some(&json!({ key: on })), true).await?;
        }
        Ok(())
    }
}

impl Engine {
    /// A local setting (desktop keeps these per account in its encrypted store; so does this —
    /// the SQLCipher database). `None` = never set, the caller applies desktop's default.
    pub fn setting(&self, key: &str) -> Option<String> {
        self.with_read(|s| repo::meta_get(s.conn(), &format!("setting:{key}"))).ok().flatten()
    }

    /// [`Engine::setting`] that tells "never set" (`Ok(None)`) from "could not be read" (`Err`). The screen lock needs the difference:
    /// an unreadable lock setting must lock the app, not read as "no lock" (security P-03).
    pub fn setting_checked(&self, key: &str) -> Result<Option<String>> {
        Ok(self.with_read(|s| repo::meta_get(s.conn(), &format!("setting:{key}")))?)
    }

    pub fn set_setting(&self, key: &str, value: Option<&str>) -> Result<()> {
        let k = format!("setting:{key}");
        self.with_store(|s| match value { Some(v) => repo::meta_set(s.conn(), &k, v), None => repo::meta_delete(s.conn(), &k) })?;
        Ok(())
    }
}

impl Engine {
    /// The authenticated REST call behind the FFI's `api_json`.
    pub async fn api_raw(&self, method: cl_net::reqwest::Method, path: &str, body: Option<&Value>) -> Result<Value> {
        Ok(self.api.request(method, path, body, true).await?)
    }

    /// A GET that does not wait out a 429 (cl-cli `burn`, a test tool: it wants to SEE the throttle, not ride it).
    pub async fn api_raw_no_429_wait(&self, path: &str) -> Result<Value> {
        Ok(self.api.request_no_429_wait(cl_net::reqwest::Method::GET, path, None::<&Value>, true).await?)
    }
}

impl Engine {
    /// Desktop ChangePasswordModal step 2: `POST /auth/change-password` with the step-up
    /// `change_token`, then swap in the fresh token pair it returns (this session stays alive while
    /// the server invalidates the others) and persist it.
    pub async fn change_password(&self, change_token: &str, current: &str, new_password: &str, logout_others: bool) -> Result<()> {
        let body = serde_json::json!({
            "change_token": change_token, "current_password": current,
            "new_password": new_password, "logout_other_devices": logout_others,
        });
        let v: Value = self.api.request(cl_net::reqwest::Method::POST, "/auth/change-password", Some(&body), true).await?;
        if let (Some(a), Some(r)) = (v.get("access_token").and_then(|x| x.as_str()), v.get("refresh_token").and_then(|x| x.as_str())) {
            self.api.set_tokens(Some(cl_net::TokenPair { access: a.to_string(), refresh: r.to_string() }));
            let s = self.store.lock().unwrap();
            repo::meta_set(s.conn(), keys::ACCESS, a)?;
            repo::meta_set(s.conn(), keys::REFRESH, r)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod setting_checked_tests {
    use crate::engine::{Engine, EngineConfig};
    use cl_store::repo;

    fn engine() -> std::sync::Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [3; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap()
    }

    /// security-2 P-03: an unreadable settings store is an error, never "the lock is not set".
    #[test]
    fn an_unreadable_store_is_an_error_not_an_absent_setting() {
        let e = engine();
        assert_eq!(e.setting_checked("screenlock.settings").unwrap(), None, "never set = Ok(None)");
        e.set_setting("screenlock.settings", Some("{\"enabled\":true}")).unwrap();
        assert_eq!(e.setting_checked("screenlock.settings").unwrap().as_deref(), Some("{\"enabled\":true}"));
        e.with_store(|s| s.conn().execute("DROP TABLE meta", []).unwrap());
        assert_eq!(e.setting("screenlock.settings"), None, "the lossy reader cannot tell the difference...");
        assert!(e.setting_checked("screenlock.settings").is_err(), "...the checked one can");
    }
}
