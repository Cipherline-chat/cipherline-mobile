//! `server_rail` (magic `CLRAIL1`, 7 bytes) — the server rail layout (order + folders) that follows
//! the account between its own devices. Wire contract: monorepo `docs/server-rail-sync.md`
//! (branch `server-rail-sync`); desktop `services/serverRailSyncService.ts`.
//!
//! Payload (exactly): `{"v":1,"updatedAt":<ms>,"layout":<desktop v2 layout object>}`.
//! Whole-layout last-write-wins by `updatedAt`:
//! - pull: a remote replaces the local layout only when STRICTLY newer; adopting sets the local
//!   `updatedAt` to the remote's and is NOT a local change (never re-published: no echo);
//! - a local edit (`rail_commit`) stamps `updatedAt = now` and publishes (3 s debounce);
//! - a layout saved before this feature counts as `updatedAt = 1` (only seeds an empty slot);
//! - the adopted layout is stored as received (normalised, never trimmed to the servers this
//!   device is in): trimming happens only when drawing, so a device missing a server never knocks
//!   it out of the shared layout. Only a real user edit persists the reconciled layout.
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Applied, Built, SlotKind};
use crate::engine::Engine;
use crate::rail;
use crate::{Result, SyncError};

pub const SLOT: &str = "server_rail";
pub const MAGIC: &str = "CLRAIL1";
/// Desktop `MAX_RAIL_PAYLOAD_BYTES`: a decrypted payload larger than this is refused.
pub const MAX_RAIL_PAYLOAD_BYTES: usize = 512 * 1024;
/// A snapshot stamped further than this into the future is refused.
const MAX_AHEAD_MS: i64 = 24 * 60 * 60 * 1000;
/// `Number.MAX_SAFE_INTEGER`.
const MAX_SAFE_INT: i64 = 9_007_199_254_740_991;

/// Device-local bookkeeping: when the layout last changed (`cipherline_server_rail_sync_ts_{uid}`).
pub(crate) const SYNC_TS_SETTING: &str = "rail.sync_ts";

/// What the slot carries (and what anti-entropy compares): the stamp and the layout's v2 JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RailSnap {
    pub updated_at: i64,
    /// Desktop v2 JSON (`rail::serialize`), "" when there is no layout.
    pub layout: String,
}

/// The payload's exact bytes (key order as desktop's `JSON.stringify`).
pub fn build_payload(s: &RailSnap) -> String {
    format!(r#"{{"v":1,"updatedAt":{},"layout":{}}}"#, s.updated_at, s.layout)
}

/// Validate a decrypted payload (untrusted): v == 1, updatedAt a safe integer > 0 and at most 24 h
/// ahead of `now`, layout an object with an `items` array, at most 512 KiB.
pub fn parse_payload(json: &str, now: i64) -> Result<RailSnap> {
    let bad = |why: &str| SyncError::State(format!("server rail snapshot refused: {why}"));
    if json.len() > MAX_RAIL_PAYLOAD_BYTES {
        return Err(bad("too large"));
    }
    let v: Value = serde_json::from_str(json).map_err(|_| bad("not JSON"))?;
    if v.get("v").and_then(Value::as_i64) != Some(1) || v.get("v").and_then(Value::as_f64) != Some(1.0) {
        return Err(bad("version"));
    }
    let ts = v.get("updatedAt").and_then(Value::as_i64).filter(|t| *t > 0 && *t <= MAX_SAFE_INT).ok_or_else(|| bad("updatedAt"))?;
    if ts > now + MAX_AHEAD_MS {
        return Err(bad("updatedAt is in the future"));
    }
    let layout = v.get("layout").filter(|l| l.get("items").is_some_and(Value::is_array)).ok_or_else(|| bad("layout"))?;
    Ok(RailSnap { updated_at: ts, layout: rail::serialize(&rail::parse(layout)) })
}

/// Whole-layout LWW: the strictly newer one wins; a tie keeps `a`.
pub fn merge(a: &RailSnap, b: &RailSnap) -> RailSnap {
    if b.updated_at > a.updated_at { b.clone() } else { a.clone() }
}

impl Engine {
    /// The local snapshot: the saved layout and its stamp (`1` for a layout saved before sync existed).
    pub(crate) fn rail_snap(&self) -> RailSnap {
        // Layout and stamp in ONE read snapshot: two `setting()` calls (or two statements) are two snapshots, and a
        // commit (a user edit or an adopt) landing between them yields a torn pair (one side's
        // layout with the other side's stamp), which a publish would then upload.
        let (layout, ts) = self.with_read(|r| {
            // ONE statement = one snapshot (a reader takes a fresh snapshot per statement, so two
            // `meta_get`s are still two).
            let (lk, tk) = (format!("setting:{}", crate::server_life::RAIL_SETTING), format!("setting:{SYNC_TS_SETTING}"));
            let (mut l, mut t) = (None, None);
            if let Ok(mut st) = r.conn().prepare("SELECT key, value FROM meta WHERE key IN (?1, ?2)") {
                if let Ok(rows) = st.query_map([&lk, &tk], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))) {
                    for (k, v) in rows.flatten() {
                        if k == lk { l = Some(v) } else { t = Some(v) }
                    }
                }
            }
            (l, t)
        });
        let Some(layout) = layout else { return RailSnap::default() };
        let ts = ts.and_then(|t| t.parse::<i64>().ok()).filter(|t| *t > 0).unwrap_or(1);
        RailSnap { updated_at: ts, layout: rail::serialize(&rail::parse_str(&layout)) }
    }

    /// A USER change to the rail (or a user-initiated restore): stamp it and publish it.
    pub(crate) fn rail_stamp_local_change(&self) {
        let last = self.setting(SYNC_TS_SETTING).and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
        let now = cl_net::api::now_ms().max(last + 1);
        let _ = self.set_setting(SYNC_TS_SETTING, Some(&now.to_string()));
        self.own_sync_changed(super::OwnSlot::Rail);
    }

    /// Save a user's edit of the layout AND stamp it, in one transaction, then publish. Two separate
    /// writes would let an adopt of a remote layout land between them: it would see the old stamp,
    /// overwrite the edit, and the stamp written afterwards would then dress the REMOTE layout up as a
    /// fresh local edit.
    pub(crate) fn rail_save_local(&self, layout_json: &str) -> Result<()> {
        {
            let mut store = self.store.lock().unwrap();
            store.tx(|c| {
                let last = cl_store::repo::meta_get(c, &format!("setting:{SYNC_TS_SETTING}"))?.and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
                let now = cl_net::api::now_ms().max(last + 1);
                cl_store::repo::meta_set(c, &format!("setting:{}", crate::server_life::RAIL_SETTING), layout_json)?;
                cl_store::repo::meta_set(c, &format!("setting:{SYNC_TS_SETTING}"), &now.to_string())
            })?;
        }
        self.own_sync_changed(super::OwnSlot::Rail);
        Ok(())
    }

    /// Adopt a strictly newer remote layout. Not a local change: no stamp of our own, no publish.
    /// The comparison with the local stamp and the two writes are one transaction: a user edit
    /// ([`Engine::rail_save_local`]) is either entirely before it (then it is newer or it is not, and
    /// the comparison is honest) or entirely after it (and wins on its own stamp).
    pub(crate) fn rail_adopt_remote(&self, remote: &RailSnap) -> Result<bool> {
        if remote.layout.is_empty() {
            return Ok(false);
        }
        let adopted = {
            let mut store = self.store.lock().unwrap();
            store.tx(|c| {
                let layout_key = format!("setting:{}", crate::server_life::RAIL_SETTING);
                let ts_key = format!("setting:{SYNC_TS_SETTING}");
                let local_ts = if cl_store::repo::meta_get(c, &layout_key)?.is_none() {
                    0
                } else {
                    cl_store::repo::meta_get(c, &ts_key)?.and_then(|t| t.parse::<i64>().ok()).filter(|t| *t > 0).unwrap_or(1)
                };
                if remote.updated_at <= local_ts {
                    return Ok(false);
                }
                cl_store::repo::meta_set(c, &layout_key, &remote.layout)?;
                cl_store::repo::meta_set(c, &ts_key, &remote.updated_at.to_string())?;
                Ok(true)
            })?
        };
        if adopted {
            self.emit(crate::engine::EngineEvent::ServersChanged);
        }
        Ok(adopted)
    }
}

pub struct Rail;

impl SlotKind for Rail {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = RailSnap;
    type Remote = RailSnap;

    fn local(e: &Engine) -> Result<RailSnap> {
        Ok(e.rail_snap())
    }
    fn is_empty(s: &RailSnap) -> bool {
        s.updated_at <= 0 || s.layout.is_empty()
    }
    fn merge(a: &RailSnap, b: &RailSnap) -> RailSnap {
        merge(a, b)
    }
    fn same(a: &RailSnap, b: &RailSnap) -> bool {
        a == b
    }
    fn decode(json: &str) -> Result<RailSnap> {
        parse_payload(json, cl_net::api::now_ms())
    }
    fn apply(e: &Engine, remote: RailSnap) -> Result<Applied<RailSnap>> {
        let changed = e.rail_adopt_remote(&remote)?;
        Ok(Applied { changed, view_state: remote })
    }
    fn build(e: &Engine, _now: i64) -> Result<Option<Built<RailSnap>>> {
        let s = e.rail_snap();
        if Self::is_empty(&s) {
            return Ok(None);
        }
        Ok(Some(Built { payload_json: build_payload(&s), state: s }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000_000;

    #[test]
    fn payload_is_byte_exact_and_round_trips() {
        let layout = r#"{"v":2,"items":["srv-a",{"id":"f1","name":"Games","color":"glow","servers":["srv-b","srv-c"]}]}"#;
        let s = parse_payload(&format!(r#"{{"v":1,"updatedAt":1800000000000,"layout":{layout}}}"#), NOW).unwrap();
        assert_eq!(s.layout, layout, "desktop's key order survives the round trip");
        // The spec's 138-byte example payload, exactly.
        let p = build_payload(&s);
        assert_eq!(p, r#"{"v":1,"updatedAt":1800000000000,"layout":{"v":2,"items":["srv-a",{"id":"f1","name":"Games","color":"glow","servers":["srv-b","srv-c"]}]}}"#);
        assert_eq!(p.len(), 138);
        assert_eq!(parse_payload(&p, NOW).unwrap(), s);
    }

    #[test]
    fn hostile_payloads_are_refused() {
        let l = r#"{"v":2,"items":[]}"#;
        for bad in [
            format!(r#"{{"v":2,"updatedAt":5,"layout":{l}}}"#),
            format!(r#"{{"v":"1","updatedAt":5,"layout":{l}}}"#),
            format!(r#"{{"v":1,"updatedAt":0,"layout":{l}}}"#),
            format!(r#"{{"v":1,"updatedAt":-3,"layout":{l}}}"#),
            format!(r#"{{"v":1,"updatedAt":1.5,"layout":{l}}}"#),
            format!(r#"{{"v":1,"updatedAt":"5","layout":{l}}}"#),
            format!(r#"{{"v":1,"updatedAt":{},"layout":{l}}}"#, NOW + MAX_AHEAD_MS + 1),
            r#"{"v":1,"updatedAt":5,"layout":{"v":2}}"#.to_owned(),
            r#"{"v":1,"updatedAt":5,"layout":["a"]}"#.to_owned(),
            r#"{"v":1,"updatedAt":5}"#.to_owned(),
            "nope".to_owned(),
            format!(r#"{{"v":1,"updatedAt":5,"layout":{{"v":2,"items":["{}"]}}}}"#, "x".repeat(MAX_RAIL_PAYLOAD_BYTES)),
        ] {
            assert!(parse_payload(&bad, NOW).is_err(), "{}", &bad[..bad.len().min(80)]);
        }
        // 24 h ahead exactly is still accepted; crafted colours are normalised away.
        let ok = parse_payload(&format!(r#"{{"v":1,"updatedAt":{},"layout":{{"v":2,"items":[{{"id":"f","name":"x","color":"red","servers":["a","b"]}}]}}}}"#, NOW + MAX_AHEAD_MS), NOW).unwrap();
        assert!(ok.layout.contains(r#""color":null"#));
    }

    #[test]
    fn lww_strictly_newer_wins_ties_keep_local() {
        let a = RailSnap { updated_at: 10, layout: "A".into() };
        let b = RailSnap { updated_at: 11, layout: "B".into() };
        let tie = RailSnap { updated_at: 10, layout: "T".into() };
        assert_eq!(merge(&a, &b), b);
        assert_eq!(merge(&b, &a), b);
        assert_eq!(merge(&a, &tie), a);
    }
}
