//! The custom theme LIBRARY, its sync stamps, the `themes` own-device sync payload and the applied-theme
//! mirror — desktop `utils/customThemeSync.ts` + `theme/activeThemeMirror.ts`, ported function for function.
//!
//! What syncs: the library (names + colours). Which theme a device SHOWS never syncs; the mirror exists only so a
//! backup restore re-applies it on the restoring device.
use std::cmp::Ordering;
use std::collections::HashSet;

use serde_json::{json, Map, Value};

use super::{normalize, CustomThemeDef, KNOBS};
use crate::own_sync::slot::is_safe_sync_id;

pub const SLOT: &str = "themes";
pub const MAGIC: &str = "CLTHM1";
pub const PAYLOAD_VERSION: i64 = 1;
pub const MAX_PAYLOAD_BYTES: usize = 128 * 1024;
pub const LIBRARY_MAX: usize = 24;
pub const ID_MAX: usize = 64;
pub const MAX_TOMBSTONES_READ: usize = 200;
pub const TOMBSTONE_TTL_MS: f64 = 30.0 * 24.0 * 60.0 * 60.0 * 1000.0;
pub const MAX_FUTURE_SKEW_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

/// Desktop `secureLocalStore` keys (backups / device transfers carry these exact names).
pub const LIBRARY_KV_KEY: &str = "cipherline_custom_themes_{uid}";
pub const META_KV_KEY: &str = "cipherline_custom_themes_meta_{uid}";
pub const ACTIVE_KV_KEY: &str = "cipherline_active_theme_{uid}";

/// A saved custom theme.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredTheme { pub id: String, pub def: CustomThemeDef }

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SyncItem { pub id: String, pub def: CustomThemeDef, pub created: f64, pub at: f64 }

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ThemeState {
    pub items: Vec<SyncItem>,
    /// id -> deleted-at, insertion order kept (a JavaScript object).
    pub tombstones: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThemeMeta {
    /// id -> (created, at), insertion order kept.
    pub stamps: Vec<(String, (f64, f64))>,
    pub tombstones: Vec<(String, f64)>,
}

pub fn safe_id(id: &str) -> bool { is_safe_sync_id(id) && id.len() <= ID_MAX }

fn is_time(v: Option<&Value>, now: f64) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|t| t.is_finite() && *t >= 0.0 && *t <= now + MAX_FUTURE_SKEW_MS)
}

fn num(f: f64) -> Value {
    if f.fract() == 0.0 && f.abs() < 9.0e15 { Value::from(f as i64) } else { serde_json::Number::from_f64(f).map(Value::Number).unwrap_or(Value::Null) }
}

fn get<'a, T>(v: &'a [(String, T)], id: &str) -> Option<&'a T> { v.iter().find(|(k, _)| k == id).map(|(_, t)| t) }

fn set<T>(v: &mut Vec<(String, T)>, id: &str, t: T) {
    match v.iter_mut().find(|(k, _)| k == id) { Some(e) => e.1 = t, None => v.push((id.to_owned(), t)) }
}

fn remove<T>(v: &mut Vec<(String, T)>, id: &str) { v.retain(|(k, _)| k != id); }

/// `JSON.stringify([name, base, glow, ...9 colours])`, compared by UTF-16 unit like JavaScript.
fn canon(i: &SyncItem) -> Vec<u16> {
    let d = &i.def;
    let mut a = vec![Value::String(d.name.clone()), Value::String(d.base.as_str().into()), Value::Bool(d.glow)];
    a.extend(d.colors.iter().map(|c| Value::String(c.clone())));
    cl_crypto::js_json::stringify(&Value::Array(a)).encode_utf16().collect()
}

fn by_created(a: &SyncItem, b: &SyncItem) -> Ordering {
    a.created.partial_cmp(&b.created).unwrap_or(Ordering::Equal).then_with(|| a.id.encode_utf16().cmp(b.id.encode_utf16()))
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

fn obj_with_id(id: &str, def: &CustomThemeDef) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), Value::String(id.into()));
    if let Value::Object(o) = def.to_value() { m.extend(o); }
    Value::Object(m)
}

// ── Library record ────────────────────────────────────────────────────────────────────────

/// The stored library -> validated themes (every item re-normalised: it can come from a backup or another device).
pub fn parse_library(raw: Option<&str>) -> Vec<StoredTheme> {
    let Some(o) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return vec![] };
    let Some(items) = o.get("items").and_then(Value::as_array) else { return vec![] };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for it in items.iter().take(LIBRARY_MAX) {
        let Some(id) = it.get("id").and_then(Value::as_str) else { continue };
        if !safe_id(id) || seen.contains(id) { continue; }
        let Ok(n) = normalize(it) else { continue };
        seen.insert(id.to_owned());
        out.push(StoredTheme { id: id.to_owned(), def: n.def });
    }
    out
}

pub fn serialize_library(items: &[StoredTheme]) -> String {
    let arr: Vec<Value> = items.iter().take(LIBRARY_MAX).map(|t| obj_with_id(&t.id, &t.def)).collect();
    cl_crypto::js_json::stringify(&json!({ "v": 1, "items": arr }))
}

// ── Meta ──────────────────────────────────────────────────────────────────────────────────

pub fn parse_meta(raw: Option<&str>, now: f64) -> ThemeMeta {
    let mut out = ThemeMeta::default();
    let Some(o) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return out };
    if o.get("v").and_then(Value::as_f64) != Some(1.0) { return out; }
    if let Some(Value::Object(st)) = o.get("stamps") {
        for (id, s) in st {
            if !safe_id(id) { continue; }
            if let (Some(c), Some(a)) = (is_time(s.get("created"), now), is_time(s.get("at"), now)) { set(&mut out.stamps, id, (c, a)); }
        }
    }
    out.tombstones = tombstones_of(o.get("tombstones"), now);
    out
}

pub fn serialize_meta(m: &ThemeMeta) -> String {
    let stamps: Map<String, Value> = m.stamps.iter().map(|(k, (c, a))| (k.clone(), json!({ "created": num(*c), "at": num(*a) }))).collect();
    let tombs: Map<String, Value> = m.tombstones.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
    cl_crypto::js_json::stringify(&json!({ "v": 1, "stamps": stamps, "tombstones": tombs }))
}

/// Desktop `buildLocalThemeState`: unstamped items get at = 1, created = 1 + position.
pub fn build_local_state(library: &[StoredTheme], meta: &ThemeMeta) -> ThemeState {
    let items: Vec<SyncItem> = library.iter().enumerate().map(|(i, t)| {
        let (created, at) = get(&meta.stamps, &t.id).copied().unwrap_or((1.0 + i as f64, 1.0));
        SyncItem { id: t.id.clone(), def: t.def.clone(), created, at }
    }).collect();
    let mut tombstones = Vec::new();
    for (id, at) in &meta.tombstones {
        match items.iter().find(|i| &i.id == id) { Some(it) if *at <= it.at => {}, _ => tombstones.push((id.clone(), *at)) }
    }
    let items = items.into_iter().filter(|i| get(&tombstones, &i.id).is_none()).collect();
    ThemeState { items, tombstones }
}

pub fn meta_from_state(s: &ThemeState) -> ThemeMeta {
    ThemeMeta { stamps: s.items.iter().map(|i| (i.id.clone(), (i.created, i.at))).collect(), tombstones: s.tombstones.clone() }
}

pub fn library_from_state(s: &ThemeState) -> Vec<StoredTheme> {
    s.items.iter().map(|i| StoredTheme { id: i.id.clone(), def: i.def.clone() }).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind { Create, Edit, Remove }

/// Stamp a LOCAL user edit: it beats whatever the ledger holds for the id even on a clock running behind.
pub fn stamp_edit(meta: &ThemeMeta, kind: EditKind, id: &str, now: f64) -> ThemeMeta {
    let mut stamps = meta.stamps.clone();
    let mut tombstones = meta.tombstones.clone();
    let last = get(&stamps, id).map(|s| s.1).unwrap_or(0.0).max(get(&tombstones, id).copied().unwrap_or(0.0));
    let at = if last >= now { last + 1.0 } else { now };
    if kind == EditKind::Remove {
        remove(&mut stamps, id);
        set(&mut tombstones, id, at);
    } else {
        remove(&mut tombstones, id);
        let created = if kind == EditKind::Create { now } else { get(&stamps, id).map(|s| s.0).unwrap_or(at) };
        set(&mut stamps, id, (created, at));
    }
    ThemeMeta { stamps, tombstones }
}

/// After a backup restore / device transfer: every theme stamped `max(now, at+1)` so the restore wins.
pub fn restamp_all(s: &ThemeState, now: f64) -> ThemeState {
    let items: Vec<SyncItem> = s.items.iter().map(|i| SyncItem { at: now.max(i.at + 1.0), ..i.clone() }).collect();
    let tombstones = s.tombstones.iter().filter(|(id, _)| !items.iter().any(|i| &i.id == id)).cloned().collect();
    ThemeState { items, tombstones }
}

// ── Merge ─────────────────────────────────────────────────────────────────────────────────

pub fn same_state(a: &ThemeState, b: &ThemeState) -> bool {
    a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|(x, y)| x.id == y.id && x.created == y.created && x.at == y.at && canon(x) == canon(y))
        && a.tombstones.len() == b.tombstones.len()
        && a.tombstones.iter().all(|(k, v)| get(&b.tombstones, k) == Some(v))
}

/// Desktop `mergeThemeStates`: per id the newer stamp wins; ties -> the smaller canonical item, item over tombstone.
pub fn merge(a: &ThemeState, b: &ThemeState, now: f64) -> ThemeState {
    let mut ids: Vec<&str> = Vec::new();
    let mut seen = HashSet::new();
    for id in a.items.iter().map(|i| i.id.as_str()).chain(b.items.iter().map(|i| i.id.as_str()))
        .chain(a.tombstones.iter().map(|t| t.0.as_str())).chain(b.tombstones.iter().map(|t| t.0.as_str())) {
        if seen.insert(id) { ids.push(id); }
    }
    let side = |s: &ThemeState, id: &str| -> Option<(Option<SyncItem>, f64)> {
        if let Some(it) = s.items.iter().find(|i| i.id == id) { return Some((Some(it.clone()), it.at)); }
        get(&s.tombstones, id).map(|t| (None, *t))
    };
    let mut items = Vec::new();
    let mut tombstones = Vec::new();
    for id in ids {
        let win = match (side(a, id), side(b, id)) {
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
    if items.len() > LIBRARY_MAX {
        items.sort_by(|p, q| q.created.partial_cmp(&p.created).unwrap_or(Ordering::Equal).then_with(|| p.id.encode_utf16().cmp(q.id.encode_utf16())));
        items.truncate(LIBRARY_MAX);
    }
    items.sort_by(by_created);
    let next = ThemeState { items, tombstones };
    if same_state(a, &next) { a.clone() } else { next }
}

// ── Payload ───────────────────────────────────────────────────────────────────────────────

pub fn build_payload(s: &ThemeState, now: f64) -> String {
    let items: Vec<Value> = s.items.iter().map(|i| json!({ "id": i.id, "theme": i.def.to_value(), "created": num(i.created), "at": num(i.at) })).collect();
    let tombs: Map<String, Value> = s.tombstones.iter().map(|(k, v)| (k.clone(), num(*v))).collect();
    cl_crypto::js_json::stringify(&json!({ "v": PAYLOAD_VERSION, "writtenAt": num(now), "items": items, "tombstones": tombs }))
}

/// Desktop `parseThemesPayload`: refuses a structurally bad / oversize / other-version payload (Err, nothing
/// changes); drops bad items one by one (re-normalised; never tombstoned).
pub fn parse_payload(text: &str, now: f64) -> Result<ThemeState, String> {
    if text.encode_utf16().count() > MAX_PAYLOAD_BYTES { return Err("themes payload too large".into()); }
    let o: Value = serde_json::from_str(text).map_err(|_| "themes payload is not valid JSON".to_owned())?;
    let o = o.as_object().ok_or_else(|| "themes payload is not an object".to_owned())?;
    if !matches!(o.get("v"), Some(Value::Number(n)) if n.as_f64() == Some(PAYLOAD_VERSION as f64)) {
        return Err(format!("unsupported themes payload version {}", o.get("v").map(|v| v.to_string()).unwrap_or_else(|| "undefined".into())));
    }
    let raw = o.get("items").and_then(Value::as_array).ok_or_else(|| "themes payload has no items".to_owned())?;
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for r in raw.iter().take(LIBRARY_MAX) {
        let Some(r) = r.as_object() else { continue };
        let Some(id) = r.get("id").and_then(Value::as_str).filter(|i| safe_id(i) && !seen.contains(*i)) else { continue };
        let (Some(created), Some(at)) = (is_time(r.get("created"), now), is_time(r.get("at"), now)) else { continue };
        let Some(Ok(n)) = r.get("theme").map(normalize) else { continue };
        seen.insert(id.to_owned());
        items.push(SyncItem { id: id.to_owned(), def: n.def, created, at });
    }
    let mut tombstones = tombstones_of(o.get("tombstones"), now);
    tombstones.retain(|(id, at)| !items.iter().any(|i| &i.id == id && i.at >= *at));
    let mut items: Vec<SyncItem> = items.into_iter().filter(|i| get(&tombstones, &i.id).is_none()).collect();
    items.sort_by(by_created);
    Ok(ThemeState { items, tombstones })
}

// ── Applied-theme mirror (desktop activeThemeMirror.ts) ───────────────────────────────────

/// Which theme this device chose: a built-in preference (incl. `system`), or a custom theme with its snapshot.
#[derive(Clone, Debug, PartialEq)]
pub enum ActiveTheme {
    Builtin(String),
    /// `snapshot` None = the stored snapshot did not validate (the library may still have the id).
    Custom { id: String, snapshot: Option<CustomThemeDef> },
}

pub fn parse_active(raw: Option<&str>) -> Option<ActiveTheme> {
    let raw = raw?;
    if raw.is_empty() || raw.encode_utf16().count() > 4096 { return None; }
    let v: Value = serde_json::from_str(raw).ok()?;
    match v.get("kind").and_then(Value::as_str)? {
        "builtin" => v.get("id").and_then(Value::as_str).filter(|p| super::is_theme_preference(p)).map(|p| ActiveTheme::Builtin(p.into())),
        "custom" => {
            let id = v.get("id").and_then(Value::as_str).filter(|i| is_safe_sync_id(i))?;
            let snapshot = v.get("snapshot").and_then(|s| normalize(s).ok()).map(|n| n.def);
            Some(ActiveTheme::Custom { id: id.into(), snapshot })
        }
        _ => None,
    }
}

pub fn serialize_active(a: &ActiveTheme) -> String {
    match a {
        ActiveTheme::Builtin(p) => cl_crypto::js_json::stringify(&json!({ "kind": "builtin", "id": p })),
        ActiveTheme::Custom { id, snapshot } => cl_crypto::js_json::stringify(&json!({ "kind": "custom", "id": id, "snapshot": snapshot.as_ref().map(CustomThemeDef::to_value) })),
    }
}

/// The knob names, re-exported for callers building a def from UI fields.
pub const KNOB_NAMES: [&str; 9] = KNOBS;
