//! The real network side of own-device sync: the `/v1/history` slot routes and the two `/v1/keys`
//! lookups, exactly the calls desktop's `services/ownSlotEnv.ts` makes.
//!
//! | what                 | call                                                              |
//! |----------------------|-------------------------------------------------------------------|
//! | revision probe       | `GET  /history/slot/:slot/meta`        → `{ backup_id, updated_at }` |
//! | download             | `GET  /history/backup?slot=`           → `{ data_b64 }`            |
//! | upload               | `POST /history/backup {size_bytes, slot}` → `{ backup_id }`, then   |
//! |                      | `POST /history/upload/:backup_id` (octet-stream)                   |
//! | my devices           | `GET  /keys/identity_keys?user_id=me`  (claims nothing)            |
//! | wrap material        | `GET  /keys/prekey_bundle?user_id=me`  (claims one-time prekeys)   |
use cl_crypto::encoding::from_b64;
use cl_crypto::envelope::RecipientDevice;
use cl_net::reqwest::Method;
use serde_json::{json, Value};

use super::slot::OwnIdentity;
use super::{Transport, MAX_SLOT_BYTES};
use crate::engine::Engine;
use crate::{Result, SyncError};

/// A full-snapshot download over a mobile link.
const SLOT_DOWNLOAD_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);

fn enc(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Slots an API answered 400 for ("unknown slot": not on this API yet), with when.
static UNAVAILABLE: std::sync::Mutex<Vec<(String, i64)>> = std::sync::Mutex::new(Vec::new());

fn mark_unavailable(slot: &str) {
    let now = cl_net::api::now_ms();
    let mut g = UNAVAILABLE.lock().unwrap();
    g.retain(|(s, _)| s != slot);
    g.push((slot.to_owned(), now));
}

/// The slot answered 400 within the last 30 minutes (only `card_styles` consults this).
pub(crate) fn slot_unavailable(slot: &str, _now: i64) -> bool {
    let now = cl_net::api::now_ms();
    UNAVAILABLE.lock().unwrap().iter().any(|(s, at)| s == slot && now - at < super::card_styles::UNAVAILABLE_BACKOFF_MS)
}

impl Engine {
    fn me(&self) -> Result<String> {
        self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))
    }
}

impl Transport for Engine {
    async fn slot_meta(&self, slot: &str) -> Result<Option<String>> {
        let v: Value = match self.api.request(Method::GET, &format!("/history/slot/{}/meta", enc(slot)), None::<&()>, true).await {
            Ok(v) => v,
            // An API that does not know the slot yet answers 400: "sync not available yet", not an error to surface.
            Err(e) if matches!(e.status(), Some(400 | 404)) => {
                if e.status() == Some(400) { mark_unavailable(slot); }
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        if v.get("backup_id").and_then(Value::as_str).is_none_or(str::is_empty) {
            return Ok(None);
        }
        Ok(match v.get("updated_at") {
            Some(Value::String(s)) => Some(s.clone()),
            Some(Value::Null) | None => None,
            Some(other) => Some(other.to_string()),
        })
    }

    async fn slot_download(&self, slot: &str) -> Result<Option<Vec<u8>>> {
        // `{ data_b64 }` is the WHOLE blob as base64 in one JSON reply (no paging on the server, and desktop reads it the same way), so the plain
        // 8 MiB JSON cap of `request` refused any library holding a few GIFs ("response is larger than allowed", report 9d57c1bb). This route
        // is the history-transfer class: the large-reply cap (base64 of at most 100 MB) and a timeout that fits it.
        let v: Value = match self.api.request_large(Method::GET, &format!("/history/backup?slot={}", enc(slot)), None, SLOT_DOWNLOAD_TIMEOUT).await {
            Ok(v) => v,
            Err(e) if e.status() == Some(404) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let Some(b) = v.get("data_b64").and_then(Value::as_str).filter(|s| !s.is_empty()) else { return Ok(None) };
        // Refuse before decoding anything: base64 of N bytes is ceil(N/3)*4 characters.
        if b.len() > MAX_SLOT_BYTES / 3 * 4 + 8 {
            return Err(SyncError::State("snapshot is larger than this build will read".into()));
        }
        Ok(Some(from_b64(b).map_err(|_| SyncError::State("snapshot is not base64".into()))?))
    }

    async fn slot_upload(&self, slot: &str, bytes: Vec<u8>) -> Result<()> {
        let init: Value = match self.api.request(Method::POST, "/history/backup", Some(&json!({ "size_bytes": bytes.len(), "slot": slot })), true).await {
            Ok(v) => v,
            // An API that does not know the slot yet (`server_rail` before its rollout) answers 400:
            // "sync not available yet". Quiet, and not a failure to retry: the slot then still reads
            // as empty, so anti-entropy (≥ 10 min apart) publishes once the API has it.
            Err(e) if e.status() == Some(400) => { mark_unavailable(slot); return Ok(()) }
            Err(e) => return Err(e.into()),
        };
        let id = init.get("backup_id").and_then(Value::as_str).filter(|s| !s.is_empty()).ok_or_else(|| SyncError::State("history/backup did not return a backup_id".into()))?;
        let _: Value = self.api.post_octets(&format!("/history/upload/{}", enc(id)), bytes).await?;
        Ok(())
    }

    async fn own_identities(&self) -> Result<Option<Vec<OwnIdentity>>> {
        let path = format!("/keys/identity_keys?user_id={}", enc(&self.me()?));
        let v: Value = match self.api.request(Method::GET, &path, None::<&()>, true).await {
            Ok(v) => v,
            Err(_) => return Ok(None),
        };
        let Some(rows) = v.as_array() else { return Ok(None) };
        let ids: Vec<OwnIdentity> = rows.iter()
            .filter_map(|d| Some(OwnIdentity { device_id: d.get("device_id")?.as_str()?.to_owned(), identity_key_pub_b64: d.get("identity_key_pub_b64")?.as_str()?.to_owned() }))
            .collect();
        // Desktop's `myDeviceIds`: lets author-less rows from the account's other devices read as ours.
        self.note_own_devices(&ids.iter().map(|d| d.device_id.clone()).collect::<Vec<_>>());
        Ok(Some(ids))
    }

    async fn own_devices(&self) -> Result<Vec<RecipientDevice>> {
        // prekey_bundle claims a one-time prekey per device per call, which is why a publish is the
        // only caller. The claimed prekey is then USED (mixed into the wrap), not thrown away.
        let path = format!("/keys/prekey_bundle?user_id={}", enc(&self.me()?));
        let v: Value = self.api.request(Method::GET, &path, None::<&()>, true).await?;
        let mine = self.device_id();
        Ok(v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| {
                let device_id = d.get("device_id")?.as_str()?.to_owned();
                if Some(&device_id) == mine.as_ref() {
                    return None;
                }
                let spk = d.get("signed_prekey")?;
                let otp = d.get("one_time_prekey").filter(|o| o.is_object()).and_then(|o| Some((o.get("prekey_id")?.as_u64()? as u32, o.get("prekey_pub_b64")?.as_str()?.to_owned())));
                Some(RecipientDevice {
                    device_id,
                    identity_pub_b64: d.get("identity_key_pub_b64")?.as_str()?.to_owned(),
                    spk_pub_b64: spk.get("pub_b64")?.as_str()?.to_owned(),
                    spk_sig_b64: spk.get("sig_b64")?.as_str()?.to_owned(),
                    otp,
                })
            })
            .collect())
    }
}
