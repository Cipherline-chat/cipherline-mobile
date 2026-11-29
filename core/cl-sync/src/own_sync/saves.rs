//! `personal_saves` (magic `CLSAV1`) — the private bookmarks that follow you between your devices
//! (desktop `utils/personalSavesSync.ts` + `services/personalSavesSyncService.ts`).
//!
//! Two scopes, one snapshot:
//!
//! - `conversation` — DM/group personal pins. Native store: the existing `pins` table, whose
//!   `(pinned, at)` row IS a pin plus its ledger entry.
//! - `channel` — channel "Save for me". Native store: `channel_saves`, the same shape.
//!
//! Payload: `{"v":1,"writtenAt":ms,"conversation":{"pins":{c:[m…]},"ledger":{c:{m:at}}},"channel":{…}}`.
//!
//! Merge (commutative, idempotent as SETS), per message:
//!
//! ```text
//! msg in pins[c]              → saved,   at ledger[c][msg] (0 if none)
//! msg in ledger[c], not pins  → TOMBSTONE, removed at ledger[c][msg]
//! ```
//!
//! Newer timestamp wins; an exact tie keeps the save; a side that never heard of an id cannot
//! outvote one that has. A pin with no ledger entry counts as time 0 (it loses only to a genuine
//! remote unpin of that same message).
use std::collections::{BTreeMap, BTreeSet};

use cl_store::{own, repo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::slot::is_safe_sync_id;
use super::{Applied, Built, OwnSlot, SlotKind};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

pub const SLOT: &str = "personal_saves";
pub const MAGIC: &str = "CLSAV1";
pub const PAYLOAD_VERSION: u64 = 1;
/// Upper bound on saved ids per scope in one snapshot (desktop `MAX_SAVES_PER_SCOPE`). Far
/// beyond any real use; exists so a hostile or corrupt payload cannot balloon memory.
pub const MAX_PER_SCOPE: usize = 20_000;
/// Unpin / unsave markers older than this are forgotten (desktop `PIN_LEDGER_TTL_MS`, 30 days).
pub const LEDGER_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// One scope: the saved ids per container (sorted, unique) and the last-write-wins ledger.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub pins: BTreeMap<String, Vec<String>>,
    pub ledger: BTreeMap<String, BTreeMap<String, i64>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavesState {
    pub conversation: Scope,
    pub channel: Scope,
}

/// A JSON timestamp as desktop's `sanitizeScope` accepts it: a finite number ≥ 0. Fractions are
/// floored (every stamp a client writes is an integer of milliseconds), and anything beyond what
/// a JavaScript double holds exactly is refused.
pub(crate) fn timestamp(v: &Value) -> Option<i64> {
    let f = v.as_f64().filter(|f| f.is_finite() && *f >= 0.0 && *f <= 9_007_199_254_740_991.0)?;
    Some(f.floor() as i64)
}

fn sides(s: &Scope, c: &str, m: &str) -> Option<(bool, i64)> {
    let present = s.pins.get(c).is_some_and(|l| l.iter().any(|x| x == m));
    let at = s.ledger.get(c).and_then(|l| l.get(m)).copied();
    if !present && at.is_none() {
        return None;
    }
    Some((present, at.unwrap_or(0)))
}

/// Merge two scopes (desktop `mergeScope`).
pub fn merge_scope(a: &Scope, b: &Scope) -> Scope {
    let containers: BTreeSet<&String> = a.pins.keys().chain(a.ledger.keys()).chain(b.pins.keys()).chain(b.ledger.keys()).collect();
    let mut out = Scope::default();
    for c in containers {
        let ids: BTreeSet<&String> = a.pins.get(c).into_iter().flatten().chain(a.ledger.get(c).into_iter().flat_map(|l| l.keys()))
            .chain(b.pins.get(c).into_iter().flatten()).chain(b.ledger.get(c).into_iter().flat_map(|l| l.keys())).collect();
        let mut live = Vec::new();
        let mut led = BTreeMap::new();
        for m in ids {
            let (x, y) = (sides(a, c, m), sides(b, c, m));
            let win = match (x, y) {
                (None, None) => continue,
                (None, Some(y)) => y,
                (Some(x), None) => x,
                (Some(x), Some(y)) if x.1 != y.1 => if x.1 > y.1 { x } else { y },
                // Exact tie: keep the save.
                (Some(x), Some(y)) => (x.0 || y.0, x.1),
            };
            if win.0 {
                live.push(m.clone());
            }
            // A 0 is "no ledger entry" — writing it would invent one.
            let ts = [a.ledger.get(c).and_then(|l| l.get(m)), b.ledger.get(c).and_then(|l| l.get(m))].into_iter().flatten().max().copied();
            if let Some(ts) = ts {
                led.insert(m.clone(), ts);
            }
        }
        if !live.is_empty() {
            out.pins.insert(c.clone(), live);
        }
        if !led.is_empty() {
            out.ledger.insert(c.clone(), led);
        }
    }
    out
}

pub fn merge_saves(a: &SavesState, b: &SavesState) -> SavesState {
    SavesState { conversation: merge_scope(&a.conversation, &b.conversation), channel: merge_scope(&a.channel, &b.channel) }
}

pub fn is_empty_saves(s: &SavesState) -> bool {
    [&s.conversation, &s.channel].iter().all(|sc| sc.pins.is_empty() && sc.ledger.is_empty())
}

/// Coerce an untrusted scope into a well-formed one. Unknown shapes are dropped, never repaired;
/// ids must be safe (they end up as map keys and database keys); timestamps must be finite and
/// non-negative; the scope is capped (desktop `sanitizeScope`).
pub fn sanitize_scope(raw: &Value) -> Scope {
    let mut out = Scope::default();
    let Some(r) = raw.as_object() else { return out };
    let mut budget = MAX_PER_SCOPE;
    if let Some(pins) = r.get("pins").and_then(Value::as_object) {
        for (c, ids) in pins {
            let Some(ids) = ids.as_array().filter(|_| is_safe_sync_id(c)) else { continue };
            let clean: BTreeSet<String> = ids.iter().filter_map(Value::as_str).filter(|m| is_safe_sync_id(m)).map(str::to_owned).collect();
            let clean: Vec<String> = clean.into_iter().take(budget).collect();
            budget -= clean.len();
            if !clean.is_empty() {
                out.pins.insert(c.clone(), clean);
            }
        }
    }
    let mut budget = MAX_PER_SCOPE;
    if let Some(ledger) = r.get("ledger").and_then(Value::as_object) {
        for (c, row) in ledger {
            let Some(row) = row.as_object().filter(|_| is_safe_sync_id(c)) else { continue };
            let mut clean = BTreeMap::new();
            for (m, at) in row {
                if budget == 0 {
                    break;
                }
                let (true, Some(at)) = (is_safe_sync_id(m), timestamp(at)) else { continue };
                clean.insert(m.clone(), at);
                budget -= 1;
            }
            if !clean.is_empty() {
                out.ledger.insert(c.clone(), clean);
            }
        }
    }
    out
}

fn scope_json(s: &Scope) -> Value {
    serde_json::to_value(s).expect("scope serialises")
}

/// Parse a decrypted snapshot payload. Anything but the exact version-1 object shape is refused.
pub fn parse_payload(json: &str) -> Result<SavesState> {
    let v: Value = serde_json::from_str(json).map_err(|_| SyncError::State("Saves snapshot payload is not valid JSON".into()))?;
    let Some(o) = v.as_object() else { return Err(SyncError::State("Saves snapshot payload is not an object".into())) };
    if o.get("v").and_then(Value::as_f64) != Some(PAYLOAD_VERSION as f64) {
        return Err(SyncError::State("Unsupported saves payload version".into()));
    }
    Ok(SavesState {
        conversation: sanitize_scope(o.get("conversation").unwrap_or(&Value::Null)),
        channel: sanitize_scope(o.get("channel").unwrap_or(&Value::Null)),
    })
}

pub fn build_payload(state: &SavesState, now: i64) -> String {
    json!({ "v": PAYLOAD_VERSION, "writtenAt": now, "conversation": scope_json(&state.conversation), "channel": scope_json(&state.channel) }).to_string()
}

/// The local state exactly as it would be published (sanitized).
pub fn publishable(s: &SavesState) -> SavesState {
    let clean = |sc: &Scope| sanitize_scope(&scope_json(sc));
    SavesState { conversation: clean(&s.conversation), channel: clean(&s.channel) }
}

// ── native storage ─────────────────────────────────────────────────────────────────────────

fn scope_from_rows(rows: Vec<(String, String, bool, i64)>) -> Scope {
    let mut s = Scope::default();
    for (c, m, on, at) in rows {
        if on {
            s.pins.entry(c.clone()).or_default().push(m.clone());
        }
        s.ledger.entry(c).or_default().insert(m, at);
    }
    for l in s.pins.values_mut() {
        l.sort();
    }
    s
}

pub(crate) fn load_state(c: &cl_store::rusqlite::Connection) -> cl_store::Result<SavesState> {
    Ok(SavesState { conversation: scope_from_rows(repo::all_pins(c)?), channel: scope_from_rows(own::channel_saves_all(c)?) })
}

/// Write `merged` into one table, row by row, and report the rows that changed.
fn write_scope(
    c: &cl_store::rusqlite::Connection,
    merged: &Scope,
    get: impl Fn(&cl_store::rusqlite::Connection, &str, &str) -> cl_store::Result<Option<(bool, i64)>>,
    put: impl Fn(&cl_store::rusqlite::Connection, &str, &str, bool, i64) -> cl_store::Result<()>,
    touched: &mut BTreeSet<String>,
) -> cl_store::Result<Vec<(String, String)>> {
    let mut newly_saved = Vec::new();
    let containers: BTreeSet<&String> = merged.pins.keys().chain(merged.ledger.keys()).collect();
    for ctr in containers {
        let ids: BTreeSet<&String> = merged.pins.get(ctr).into_iter().flatten().chain(merged.ledger.get(ctr).into_iter().flat_map(|l| l.keys())).collect();
        for m in ids {
            let on = merged.pins.get(ctr).is_some_and(|l| l.contains(m));
            let prev = get(c, ctr, m)?;
            // A save with no ledger entry on either side keeps its stored stamp (0 for a new row).
            let at = merged.ledger.get(ctr).and_then(|l| l.get(m)).copied().or(prev.map(|p| p.1)).unwrap_or(0);
            if prev != Some((on, at)) {
                put(c, ctr, m, on, at)?;
                touched.insert(ctr.clone());
            }
            if on && !prev.is_some_and(|p| p.0) {
                newly_saved.push((ctr.clone(), m.clone()));
            }
        }
    }
    Ok(newly_saved)
}

pub struct Saves;

impl SlotKind for Saves {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = SavesState;
    type Remote = SavesState;

    fn local(e: &Engine) -> Result<SavesState> {
        Ok(publishable(&e.with_read(|s| load_state(s.conn()))?))
    }
    fn is_empty(s: &SavesState) -> bool {
        is_empty_saves(s)
    }
    fn merge(a: &SavesState, b: &SavesState) -> SavesState {
        merge_saves(a, b)
    }
    fn same(a: &SavesState, b: &SavesState) -> bool {
        a == b
    }
    fn decode(json: &str) -> Result<SavesState> {
        parse_payload(json)
    }

    /// Merge the remote into the stored pins and channel saves, in ONE transaction that re-reads
    /// local state first — so a pin made while the snapshot was on the network is never overwritten.
    /// A pin that arrives means save-forever, exactly as for a pin op that arrives in an envelope.
    fn apply(e: &Engine, remote: SavesState) -> Result<Applied<SavesState>> {
        let now = cl_net::api::now_ms();
        let mut touched = BTreeSet::new();
        let changed = {
            let mut store = e.store.lock().unwrap();
            store.tx(|c| {
                let local = load_state(c)?;
                let merged = merge_saves(&local, &remote);
                if merged == local {
                    return Ok(false);
                }
                let saved = write_scope(c, &merged.conversation, |c, a, b| own::pin_row(c, a, b), |c, a, b, on, at| own::pin_put(c, a, b, on, at), &mut touched)?;
                for (_, m) in saved {
                    repo::set_saved(c, &m, true, now)?;
                }
                write_scope(c, &merged.channel, |c, a, b| own::channel_save_row(c, a, b), |c, a, b, on, at| own::channel_save_put(c, a, b, on, at), &mut touched)?;
                own::prune_pin_tombstones(c, now - LEDGER_TTL_MS)?;
                Ok(true)
            })?
        };
        if !touched.is_empty() {
            // Pinned panels and "Saved for you" lists re-read these chats.
            e.emit(EngineEvent::MessagesChanged(touched.into_iter().collect()));
        }
        Ok(Applied { changed, view_state: publishable(&remote) })
    }

    fn build(e: &Engine, now: i64) -> Result<Option<Built<SavesState>>> {
        let state = Self::local(e)?;
        Ok(Some(Built { payload_json: build_payload(&state, now), state }))
    }
}

impl Engine {
    /// Channel "Save for me" (desktop `handlePersonalChannelSave`): a private, synced bookmark that
    /// also keeps the message out of the retention sweep. `message_id` may be this device's row id or
    /// the server's; the snapshot always carries the server's row id when one is known.
    /// The stamp is `max(now, last + 1)` so a local edit beats whatever the ledger already holds,
    /// even when this clock runs behind the device that wrote it.
    pub fn set_channel_saved(&self, channel_id: &str, message_id: &str, saved: bool) -> Result<()> {
        let wire_id = self.with_store(|s| repo::server_id_of(s.conn(), message_id)).ok().flatten().unwrap_or_else(|| message_id.to_owned());
        if !is_safe_sync_id(channel_id) || !is_safe_sync_id(&wire_id) {
            return Err(SyncError::State("Can't save this message.".into()));
        }
        let now = cl_net::api::now_ms();
        self.with_store(|s| -> cl_store::Result<()> {
            let prev = own::channel_save_row(s.conn(), channel_id, &wire_id)?;
            let at = match prev { Some((_, last)) if last >= now => last + 1, _ => now };
            own::channel_save_put(s.conn(), channel_id, &wire_id, saved, at)?;
            // The one gesture is both the keep-forever retention save it always was and the bookmark.
            repo::set_saved(s.conn(), message_id, saved, now)
        })?;
        self.emit(EngineEvent::MessagesChanged(vec![channel_id.to_owned()]));
        self.own_sync_changed(OwnSlot::Saves);
        Ok(())
    }

    /// Message ids saved with "Save for me" in this channel, newest first (server row ids).
    pub fn channel_saved_ids(&self, channel_id: &str) -> Vec<String> {
        self.with_read(|s| own::channel_saved_ids(s.conn(), channel_id)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope(pins: &[(&str, &[&str])], ledger: &[(&str, &str, i64)]) -> Scope {
        let mut s = Scope::default();
        for (c, ids) in pins {
            s.pins.insert((*c).into(), ids.iter().map(|x| (*x).into()).collect());
        }
        for (c, m, at) in ledger {
            s.ledger.entry((*c).into()).or_default().insert((*m).into(), *at);
        }
        s
    }

    #[test]
    fn newer_stamp_wins_in_either_order() {
        let saved = scope(&[("c", &["m"])], &[("c", "m", 10)]);
        let unpinned = scope(&[], &[("c", "m", 20)]);
        for (a, b) in [(&saved, &unpinned), (&unpinned, &saved)] {
            let m = merge_scope(a, b);
            assert!(m.pins.is_empty(), "the later unpin wins");
            assert_eq!(m.ledger["c"]["m"], 20, "and its tombstone is kept");
        }
        let later_save = scope(&[("c", &["m"])], &[("c", "m", 30)]);
        assert_eq!(merge_scope(&unpinned, &later_save).pins["c"], vec!["m".to_string()]);
    }

    #[test]
    fn an_exact_tie_keeps_the_save() {
        let a = scope(&[("c", &["m"])], &[("c", "m", 10)]);
        let b = scope(&[], &[("c", "m", 10)]);
        assert_eq!(merge_scope(&a, &b), merge_scope(&b, &a));
        assert_eq!(merge_scope(&a, &b).pins["c"], vec!["m".to_string()]);
    }

    #[test]
    fn a_pin_with_no_ledger_is_time_zero_and_loses_only_to_a_real_unpin() {
        let old_pin = scope(&[("c", &["m"])], &[]);
        let unpin = scope(&[], &[("c", "m", 5)]);
        assert!(merge_scope(&old_pin, &unpin).pins.is_empty());
        // Against a side that never heard of it, the pin stays and no ledger entry is invented.
        let m = merge_scope(&old_pin, &Scope::default());
        assert_eq!(m.pins["c"], vec!["m".to_string()]);
        assert!(m.ledger.is_empty());
    }

    #[test]
    fn merge_is_commutative_idempotent_and_associative_as_sets() {
        let a = scope(&[("c1", &["a", "b"])], &[("c1", "a", 5), ("c1", "b", 7)]);
        let b = scope(&[("c1", &["b"]), ("c2", &["x"])], &[("c1", "a", 9), ("c2", "x", 1)]);
        let c = scope(&[], &[("c1", "b", 8), ("c2", "x", 1)]);
        assert_eq!(merge_scope(&a, &b), merge_scope(&b, &a));
        assert_eq!(merge_scope(&a, &a), a);
        assert_eq!(merge_scope(&merge_scope(&a, &b), &c), merge_scope(&a, &merge_scope(&b, &c)));
    }

    #[test]
    fn hostile_payloads_are_sanitized_not_trusted() {
        let raw = json!({
            "pins": { "ok": ["m1", "m1", "../etc", "a/b", 5, null, "", "x".repeat(129)], "../bad": ["m2"], "c2": "notalist", "": ["m"] },
            "ledger": { "ok": { "m1": 5, "m2": -1, "m3": "x", "m4": null, "../m5": 1, "m6": 1.9, "m7": 1e300 }, "bad/c": { "m": 1 }, "c3": [1], "c4": 7 }
        });
        let s = sanitize_scope(&raw);
        assert_eq!(s.pins.keys().collect::<Vec<_>>(), vec!["ok"]);
        assert_eq!(s.pins["ok"], vec!["m1".to_string()]);
        assert_eq!(s.ledger["ok"].keys().cloned().collect::<Vec<_>>(), vec!["m1".to_string(), "m6".to_string()]);
        assert_eq!(s.ledger["ok"]["m6"], 1, "fractions floor");
        assert_eq!(s.ledger.len(), 1);
        assert!(sanitize_scope(&json!([1, 2])).pins.is_empty());
        assert!(sanitize_scope(&json!("x")).ledger.is_empty());
    }

    #[test]
    fn the_scope_cap_bounds_memory() {
        let ids: Vec<String> = (0..MAX_PER_SCOPE + 500).map(|i| format!("m{i}")).collect();
        let ledger: serde_json::Map<String, Value> = ids.iter().map(|i| (i.clone(), json!(1))).collect();
        let s = sanitize_scope(&json!({ "pins": { "c": ids }, "ledger": { "c": ledger } }));
        assert_eq!(s.pins["c"].len(), MAX_PER_SCOPE);
        assert_eq!(s.ledger["c"].len(), MAX_PER_SCOPE);
    }

    #[test]
    fn payload_round_trips_desktops_shape() {
        // Built from desktop's `buildSavesPayload` shape: pins sorted per container, numeric stamps.
        let desktop = r#"{"v":1,"writtenAt":1790000000000,"conversation":{"pins":{"conv-1":["m-a","m-b"]},"ledger":{"conv-1":{"m-a":1789999999000,"m-b":1789999999500,"m-gone":1789999990000}}},"channel":{"pins":{},"ledger":{}}}"#;
        let st = parse_payload(desktop).unwrap();
        assert_eq!(st.conversation.pins["conv-1"], vec!["m-a".to_string(), "m-b".to_string()]);
        assert_eq!(st.conversation.ledger["conv-1"]["m-gone"], 1789999990000);
        assert!(st.channel.pins.is_empty());
        let back: Value = serde_json::from_str(&build_payload(&st, 1790000000000)).unwrap();
        assert_eq!(back, serde_json::from_str::<Value>(desktop).unwrap());
    }

    #[test]
    fn malformed_payloads_are_rejected_not_coerced() {
        for bad in ["", "not json", "[]", "5", r#"{"v":2}"#, r#"{"v":"1"}"#, r#"{}"#, "null"] {
            assert!(parse_payload(bad).is_err(), "{bad}");
        }
        // A missing scope is an empty one, not an error (desktop `sanitizeScope(undefined)`).
        assert!(is_empty_saves(&parse_payload(r#"{"v":1}"#).unwrap()));
    }
}
