//! YOUR custom entrance sound on this device (desktop `ownStore.ts` + `transfer.ts`). One per account.
//!
//! Never on the server: the server keeps only `custom:<id>` in `entrance_sound`. At rest the transfer record
//! (`{ v:1, id, at, durationMs, b64 }`, or the removal tombstone `{ v:1, id:null, at }`) lives in the encrypted
//! database under the same meta key the My Emojis own-device slot and the backup vault already carry, so it
//! reaches your other devices (desktop included) with no new wire format: the slot / backup code merges it
//! last-writer-wins on `at`, and this module only reads and writes the stored value.
use cl_crypto::encoding::{b64, from_b64};
use cl_store::repo;
use serde_json::{json, Value};

use super::{check_sound_bytes, content_id, is_content_id};
use crate::engine::Engine;
use crate::own_sync::emojis::{sound_at, SOUND_META};
use crate::own_sync::OwnSlot;
use crate::{Result, SyncError};

#[derive(Clone, Debug, PartialEq)]
pub struct OwnSound {
    pub id: String,
    pub size: i64,
    pub duration_ms: i64,
    pub at: i64,
}

fn stored(e: &Engine) -> Option<Value> {
    e.meta(SOUND_META).ok().flatten().and_then(|j| serde_json::from_str::<Value>(&j).ok()).filter(|v| sound_at(v).is_some())
}

impl Engine {
    /// The current sound (None when none / removed).
    pub fn own_sound(&self) -> Option<OwnSound> {
        let v = stored(self)?;
        let id = v.get("id")?.as_str().filter(|i| is_content_id(i))?.to_owned();
        let b64s = v.get("b64")?.as_str()?;
        Some(OwnSound {
            id,
            size: (b64s.len() / 4 * 3) as i64,
            duration_ms: v.get("durationMs").and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as i64,
            at: v.get("at").and_then(Value::as_f64).unwrap_or(0.0) as i64,
        })
    }

    /// The bytes of the current sound, verified against its id; None if absent or unreadable.
    pub fn own_sound_bytes(&self) -> Option<Vec<u8>> {
        let v = stored(self)?;
        let id = v.get("id")?.as_str()?;
        let bytes = from_b64(v.get("b64")?.as_str()?).ok()?;
        check_sound_bytes(&bytes, Some(id)).ok().map(|_| bytes)
    }

    /// Store `bytes` as THE custom sound (replacing any other); returns the content id. `at` is now, or one
    /// past the stored stamp so a set always wins the merge on your other devices.
    pub fn own_sound_set(&self, bytes: &[u8], duration_ms: i64) -> Result<String> {
        check_sound_bytes(bytes, None).map_err(|r| SyncError::State(format!("invalid_sound:{}", r.code())))?;
        let id = content_id(bytes);
        let prev_at = stored(self).as_ref().and_then(sound_at).unwrap_or(0.0) as i64;
        let at = cl_net::api::now_ms().max(prev_at + 1);
        let rec = json!({ "v": 1, "id": id, "at": at, "durationMs": duration_ms.max(0), "b64": b64(bytes) });
        self.with_store(|s| repo::meta_set(s.conn(), SOUND_META, &rec.to_string())).map_err(|er| SyncError::State(er.to_string()))?;
        self.own_sync_changed(OwnSlot::Emojis);
        Ok(id)
    }

    /// Remove it, leaving a tombstone so an older copy on another device cannot resurrect it.
    pub fn own_sound_remove(&self) -> Result<()> {
        let Some(prev) = stored(self) else { return Ok(()) };
        if prev.get("id").is_some_and(Value::is_null) {
            return Ok(());
        }
        let at = cl_net::api::now_ms().max(sound_at(&prev).unwrap_or(0.0) as i64 + 1);
        self.with_store(|s| repo::meta_set(s.conn(), SOUND_META, &json!({ "v": 1, "id": null, "at": at }).to_string())).map_err(|er| SyncError::State(er.to_string()))?;
        self.own_sync_changed(OwnSlot::Emojis);
        Ok(())
    }
}
