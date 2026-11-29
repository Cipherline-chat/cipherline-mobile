//! `card_styles` (magic `CLSTY1`) — the "My styles" message-card library that follows the account
//! between its own devices. Wire contract: `cn-scratch/orch/card-style-sync-contract.md` (desktop branch
//! `card-style-sync`, `utils/cardStyleSync.ts`, ported here function for function).
//!
//! Payload: `{"v":1,"writtenAt":ms,"items":[{id,name,style,created,at}],"tombstones":{id:ms}}`.
//! Per-item last-writer-wins with tombstones; a tie keeps the item; two items with one stamp: the
//! lower canonical `[name, style]` JSON wins. Every received style goes through `card_style::normalize`
//! (a style this build cannot validate is dropped, never preserved).
//!
//! This app never edits the library (styles are made on desktop), so it publishes only for
//! anti-entropy (a restore / transfer brought styles the slot lacks) and never for a local edit.
//! An API without the slot answers 400 to every call: "sync not available yet", silent, and this
//! slot then stands down for 30 minutes (contract §4) so a republish does not keep claiming the
//! other devices' one-time prekeys for an upload the server will refuse.
use std::collections::{BTreeMap, HashMap, HashSet};

use cl_crypto::js_json;
use cl_store::repo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use super::slot::is_safe_sync_id;
use super::{Applied, Built, OwnSlot, SlotKind};
use crate::card_style::{self, LibraryItem};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

pub const SLOT: &str = "card_styles";
pub const MAGIC: &str = "CLSTY1";
pub const MAX_PAYLOAD_BYTES: usize = 256 * 1024;
pub const ID_MAX: usize = 64;
pub const MAX_TOMBSTONES_READ: usize = 200;
pub const TOMBSTONE_TTL_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;
pub const MAX_FUTURE_SKEW_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;
/// After a 400 (an API without the slot), every attempt waits this long.
pub const UNAVAILABLE_BACKOFF_MS: i64 = 30 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SyncItem {
    pub id: String,
    pub name: String,
    pub style: Value,
    pub created: f64,
    pub at: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StyleState {
    pub items: Vec<SyncItem>,
    /// id -> deleted-at (insertion order kept, like a JavaScript object).
    pub tombstones: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleMeta {
    pub stamps: BTreeMap<String, (f64, f64)>,
    pub tombstones: Vec<(String, f64)>,
}

fn is_time(v: Option<&Value>, now: f64) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0 && *t <= now + MAX_FUTURE_SKEW_MS)
}

fn safe_id(id: &str) -> bool {
    is_safe_sync_id(id) && id.len() <= ID_MAX
}

fn num(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 { Value::from(f as i64) } else { serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null) }
}

/// `JSON.stringify([name, style])`, compared by UTF-16 code unit like JavaScript's `<=`.
fn canon(i: &SyncItem) -> Vec<u16> {
    js_json::stringify(&json!([i.name, i.style])).encode_utf16().collect()
}

fn by_created(a: &SyncItem, b: &SyncItem) -> std::cmp::Ordering {
    a.created.partial_cmp(&b.created).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.id.encode_utf16().cmp(b.id.encode_utf16()))
}

/// JavaScript `trim` then `slice(0, n)`.
fn trim_slice(s: &str, n: usize) -> String {
    let t = s.trim_matches(|c: char| matches!(c, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'));
    let mut out = String::new();
    let mut units = 0;
    for c in t.chars() {
        units += c.len_utf16();
        if units > n { break; }
        out.push(c);
    }
    out
}

fn tomb_get(t: &[(String, f64)], id: &str) -> Option<f64> {
    t.iter().find(|(k, _)| k == id).map(|(_, v)| *v)
}

fn tombstones_of(v: Option<&Value>, now: f64) -> Vec<(String, f64)> {
    let mut out = Vec::new();
    if let Some(Value::Object(o)) = v {
        for (id, at) in o.iter().take(MAX_TOMBSTONES_READ) {
            if let (true, Some(t)) = (safe_id(id), is_time(Some(at), now)) { out.push((id.clone(), t)); }
        }
    }
    out
}

/// Desktop `parseStyleMeta`: anything malformed reads as empty.
pub fn parse_meta(raw: Option<&str>, now: f64) -> StyleMeta {
    let mut out = StyleMeta::default();
    let Some(o) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return out };
    if o.get("v").and_then(Value::as_f64) != Some(1.0) { return out; }
    if let Some(Value::Object(st)) = o.get("stamps") {
        for (id, s) in st {
            if !safe_id(id) { continue; }
            if let (Some(c), Some(a)) = (is_time(s.get("created"), now), is_time(s.get("at"), now)) { out.stamps.insert(id.clone(), (c, a)); }
        }
    }
    out.tombstones = tombstones_of(o.get("tombstones"), now);
    out
}

pub fn serialize_meta(m: &StyleMeta) -> String {
    let stamps: Map<String, Value> = m.stamps.iter().map(|(k, (c, a))| (k.clone(), json!({ "created": num(*c), "at": num(*a) }))).collect();
    let tombs: Map<String, Value> = m.tombstones.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
    json!({ "v": 1, "stamps": stamps, "tombstones": tombs }).to_string()
}

/// Desktop `buildLocalState`: unstamped items get `at = 1`, `created = 1 + position`.
pub fn build_local_state(library: &[LibraryItem], meta: &StyleMeta) -> StyleState {
    let items: Vec<SyncItem> = library.iter().enumerate().map(|(i, e)| {
        let (created, at) = meta.stamps.get(&e.id).copied().unwrap_or((1.0 + i as f64, 1.0));
        SyncItem { id: e.id.clone(), name: e.name.clone(), style: e.style.clone(), created, at }
    }).collect();
    let live: HashMap<&str, f64> = items.iter().map(|i| (i.id.as_str(), i.at)).collect();
    let tombstones: Vec<(String, f64)> = meta.tombstones.iter().filter(|(id, at)| live.get(id.as_str()).is_none_or(|ia| *at > *ia)).cloned().collect();
    let items = items.iter().filter(|i| tomb_get(&tombstones, &i.id).is_none()).cloned().collect();
    StyleState { items, tombstones }
}

pub fn meta_from_state(s: &StyleState) -> StyleMeta {
    StyleMeta { stamps: s.items.iter().map(|i| (i.id.clone(), (i.created, i.at))).collect(), tombstones: s.tombstones.clone() }
}

/// Desktop `restampAll`: after a backup restore / device transfer the restored library wins.
pub fn restamp_all(s: &StyleState, now: f64) -> StyleState {
    let items: Vec<SyncItem> = s.items.iter().map(|i| SyncItem { at: now.max(i.at + 1.0), ..i.clone() }).collect();
    let tombstones = s.tombstones.iter().filter(|(id, _)| !items.iter().any(|i| &i.id == id)).cloned().collect();
    StyleState { items, tombstones }
}

pub fn same_state(a: &StyleState, b: &StyleState) -> bool {
    a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|(x, y)| x.id == y.id && x.created == y.created && x.at == y.at && canon(x) == canon(y))
        && a.tombstones.len() == b.tombstones.len()
        && a.tombstones.iter().all(|(k, v)| tomb_get(&b.tombstones, k) == Some(*v))
}

/// Desktop `mergeStyleStates`. Returns `a` itself (cloned) when the result equals it.
pub fn merge(a: &StyleState, b: &StyleState, now: f64) -> StyleState {
    let mut ids: Vec<&str> = Vec::new();
    let mut seen = HashSet::new();
    for id in a.items.iter().map(|i| i.id.as_str()).chain(b.items.iter().map(|i| i.id.as_str()))
        .chain(a.tombstones.iter().map(|t| t.0.as_str())).chain(b.tombstones.iter().map(|t| t.0.as_str())) {
        if seen.insert(id) { ids.push(id); }
    }
    let side = |s: &'_ StyleState, id: &str| -> Option<(Option<SyncItem>, f64)> {
        if let Some(it) = s.items.iter().find(|i| i.id == id) { return Some((Some(it.clone()), it.at)); }
        tomb_get(&s.tombstones, id).map(|t| (None, t))
    };
    let mut items = Vec::new();
    let mut tombstones = Vec::new();
    for id in ids {
        let (x, y) = (side(a, id), side(b, id));
        let win = match (x, y) {
            (None, Some(y)) => y,
            (Some(x), None) => x,
            (Some(x), Some(y)) => {
                if x.1 != y.1 { if x.1 > y.1 { x } else { y } }
                else if let (Some(xi), Some(yi)) = (&x.0, &y.0) { if canon(xi) <= canon(yi) { x } else { y } }
                else if x.0.is_some() { x } else { y }
            }
            (None, None) => continue,
        };
        match win.0 {
            Some(it) => items.push(it),
            None => if now - win.1 < TOMBSTONE_TTL_MS { tombstones.push((id.to_owned(), win.1)); },
        }
    }
    if items.len() > card_style::LIBRARY_MAX {
        items.sort_by(|p, q| q.created.partial_cmp(&p.created).unwrap_or(std::cmp::Ordering::Equal).then_with(|| p.id.encode_utf16().cmp(q.id.encode_utf16())));
        items.truncate(card_style::LIBRARY_MAX);
    }
    items.sort_by(by_created);
    let next = StyleState { items, tombstones };
    if same_state(a, &next) { a.clone() } else { next }
}

pub fn build_payload(s: &StyleState, now: f64) -> String {
    let items: Vec<Value> = s.items.iter().map(|i| json!({ "id": i.id, "name": i.name, "style": i.style, "created": num(i.created), "at": num(i.at) })).collect();
    let tombs: Map<String, Value> = s.tombstones.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
    json!({ "v": 1, "writtenAt": num(now), "items": items, "tombstones": tombs }).to_string()
}

/// Desktop `parseStylesPayload`: refuses the whole payload when structurally invalid or another
/// version; drops bad items one by one; stores the NORMALISED style.
pub fn parse_payload(text: &str, now: f64) -> Result<StyleState> {
    let bad = |why: &str| SyncError::State(format!("card styles snapshot refused: {why}"));
    if text.encode_utf16().count() > MAX_PAYLOAD_BYTES { return Err(bad("too large")); }
    let o: Value = serde_json::from_str(text).map_err(|_| bad("not JSON"))?;
    let o = o.as_object().ok_or_else(|| bad("not an object"))?;
    if o.get("v").and_then(Value::as_f64) != Some(1.0) { return Err(bad("version")); }
    let raw_items = o.get("items").and_then(Value::as_array).ok_or_else(|| bad("no items"))?;
    let mut items: Vec<SyncItem> = Vec::new();
    let mut seen = HashSet::new();
    for r in raw_items.iter().take(card_style::LIBRARY_MAX) {
        let Some(r) = r.as_object() else { continue };
        let Some(id) = r.get("id").and_then(Value::as_str).filter(|i| safe_id(i) && !seen.contains(*i)) else { continue };
        let Some(name) = r.get("name").and_then(Value::as_str) else { continue };
        let (Some(created), Some(at)) = (is_time(r.get("created"), now), is_time(r.get("at"), now)) else { continue };
        let name = trim_slice(name, card_style::LIBRARY_NAME_MAX);
        let Some(style) = r.get("style").and_then(card_style::normalize) else { continue };
        if name.is_empty() { continue; }
        seen.insert(id.to_owned());
        items.push(SyncItem { id: id.to_owned(), name, style, created, at });
    }
    let mut tombstones = tombstones_of(o.get("tombstones"), now);
    tombstones.retain(|(id, at)| !items.iter().any(|i| &i.id == id && i.at >= *at));
    let mut items: Vec<SyncItem> = items.into_iter().filter(|i| tomb_get(&tombstones, &i.id).is_none()).collect();
    items.sort_by(by_created);
    Ok(StyleState { items, tombstones })
}

// ── local storage ─────────────────────────────────────────────────────────────────────────

pub(crate) fn load_library(c: &cl_store::rusqlite::Connection) -> Vec<LibraryItem> {
    repo::meta_get(c, card_style::LIBRARY_META).ok().flatten().map(|r| card_style::read_library(&r)).unwrap_or_default()
}

fn load_state(c: &cl_store::rusqlite::Connection, now: f64) -> StyleState {
    let meta = parse_meta(repo::meta_get(c, card_style::LIBRARY_STAMPS_META).ok().flatten().as_deref(), now);
    build_local_state(&load_library(c), &meta)
}

/// Persist a state as the library (display order) and its meta record.
pub(crate) fn persist(c: &cl_store::rusqlite::Connection, s: &StyleState) -> cl_store::Result<()> {
    let lib: Vec<LibraryItem> = s.items.iter().map(|i| LibraryItem { id: i.id.clone(), name: i.name.clone(), style: i.style.clone() }).collect();
    repo::meta_set(c, card_style::LIBRARY_META, &card_style::write_library(&lib))?;
    repo::meta_set(c, card_style::LIBRARY_STAMPS_META, &serialize_meta(&meta_from_state(s)))
}

// ── backups and device transfers (desktop `kv`) ───────────────────────────────────────────

pub fn is_kv_key(k: &str) -> bool {
    k == card_style::LIBRARY_KV_KEY || k == card_style::LIBRARY_META_KV_KEY || k == card_style::MODE_KV_KEY
}

/// This device's library, its meta record and the reader's mode as desktop `kv` entries (raw JSON strings,
/// exactly what desktop's own `secureLocalStore` holds under those keys). Nothing for what was never set.
pub fn export_kv(c: &cl_store::rusqlite::Connection) -> Map<String, Value> {
    let mut out = Map::new();
    if repo::meta_get(c, card_style::LIBRARY_META).ok().flatten().is_some() {
        out.insert(card_style::LIBRARY_KV_KEY.into(), Value::String(card_style::write_library(&load_library(c))));
        let now = cl_net::api::now_ms() as f64;
        let meta = parse_meta(repo::meta_get(c, card_style::LIBRARY_STAMPS_META).ok().flatten().as_deref(), now);
        out.insert(card_style::LIBRARY_META_KV_KEY.into(), Value::String(serialize_meta(&meta)));
    }
    if let Some(m) = repo::meta_get(c, &format!("setting:{}", card_style::MODE_SETTING)).ok().flatten().filter(|m| card_style::USER_MODES.contains(&m.as_str())) {
        out.insert(card_style::MODE_KV_KEY.into(), Value::String(m));
    }
    out
}

/// Apply carried `kv` entries (desktop's restore rule: each carried key replaces this device's). The
/// library is re-validated item by item; the meta record is kept only in its valid form. Returns
/// whether a library was carried.
pub fn import_kv(c: &cl_store::rusqlite::Connection, kv: &Map<String, Value>, now_ms: i64) -> bool {
    if let Some(m) = kv.get(card_style::MODE_KV_KEY).and_then(Value::as_str).filter(|m| card_style::USER_MODES.contains(m)) {
        let _ = repo::meta_set(c, &format!("setting:{}", card_style::MODE_SETTING), m);
    }
    let Some(raw) = kv.get(card_style::LIBRARY_KV_KEY).and_then(Value::as_str) else { return false };
    let items = card_style::read_library(raw);
    if repo::meta_set(c, card_style::LIBRARY_META, &card_style::write_library(&items)).is_err() { return false; }
    if let Some(m) = kv.get(card_style::LIBRARY_META_KV_KEY).and_then(Value::as_str) {
        let meta = parse_meta(Some(m), now_ms as f64);
        let _ = repo::meta_set(c, card_style::LIBRARY_STAMPS_META, &serialize_meta(&meta));
    }
    true
}

pub struct CardStyles;

impl SlotKind for CardStyles {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = StyleState;
    type Remote = StyleState;

    fn local(e: &Engine) -> Result<StyleState> {
        let now = cl_net::api::now_ms() as f64;
        Ok(e.with_read(|s| -> cl_store::Result<StyleState> { Ok(load_state(s.conn(), now)) })?)
    }
    fn is_empty(s: &StyleState) -> bool {
        s.items.is_empty() && s.tombstones.is_empty()
    }
    fn merge(a: &StyleState, b: &StyleState) -> StyleState {
        merge(a, b, cl_net::api::now_ms() as f64)
    }
    fn same(a: &StyleState, b: &StyleState) -> bool {
        same_state(a, b)
    }
    fn decode(text: &str) -> Result<StyleState> {
        parse_payload(text, cl_net::api::now_ms() as f64)
    }
    fn apply(e: &Engine, remote: StyleState) -> Result<Applied<StyleState>> {
        let now = cl_net::api::now_ms() as f64;
        let changed = {
            let mut store = e.store.lock().unwrap();
            store.tx(|c| {
                let local = load_state(c, now);
                let merged = merge(&local, &remote, now);
                if same_state(&merged, &local) { return Ok(false); }
                persist(c, &merged)?;
                Ok(true)
            })?
        };
        Ok(Applied { changed, view_state: remote })
    }
    fn build(e: &Engine, now: i64) -> Result<Option<Built<StyleState>>> {
        let state = Self::local(e)?;
        Ok(Some(Built { payload_json: build_payload(&state, now as f64), state }))
    }
}

impl Engine {
    /// "My styles", in display order, every item re-validated.
    pub fn card_library(&self) -> Vec<LibraryItem> {
        self.with_read(|s| -> cl_store::Result<Vec<LibraryItem>> { Ok(load_library(s.conn())) }).unwrap_or_default()
    }

    /// A backup restore / device transfer brought a library (and maybe its meta record): restamp so
    /// the restored library wins, then publish (contract §4). Blocking DB work only.
    pub(crate) fn card_library_restored(&self) {
        let now = cl_net::api::now_ms() as f64;
        let restamped = self.with_store(|s| -> cl_store::Result<bool> {
            let st = load_state(s.conn(), now);
            if st.items.is_empty() { return Ok(false); }
            persist(s.conn(), &restamp_all(&st, now))?;
            Ok(true)
        }).unwrap_or(false);
        if restamped {
            self.emit(EngineEvent::OwnDataChanged(SLOT.into()));
            self.own_sync_changed(OwnSlot::CardStyles);
        }
    }
}

#[cfg(test)]
mod tests;
