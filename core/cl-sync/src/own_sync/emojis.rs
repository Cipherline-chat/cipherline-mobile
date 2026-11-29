//! `personal_emojis` (magic `CLEMJ1`) — the My Emojis library across your devices (desktop
//! `utils/personalEmoji/{library,token}.ts`, `services/personalEmojiSyncService.ts`).
//!
//! Payload: `{"v":1,"writtenAt":ms,"entries":[…],"tombstones":{id:at},"files":{id:b64(image)},
//! "entranceSound"?:…}`. An entry is `{id,name,mime,animated,size,order,at,addedAt}`; `id` is
//! `p_` + the first 32 hex of SHA-256(image bytes), so the id proves the bytes. The image travels as
//! plaintext INSIDE the encrypted body (≤ 256 KB, ≤ 100 emojis) and every receiving device re-seals
//! it under its own key — no at-rest key crosses devices.
//!
//! Merge: an entry is mutable (rename, reorder), so each carries its own last-modified stamp `at`
//! and deletion is a tombstone map. Per id the newest of {local, remote} (by `at`) is the candidate;
//! a tombstone newer than the candidate deletes it; an exact tie keeps the entry. The result is then
//! normalised by pure functions of the merged SET only (sort, de-duplicate names, trim to the 100
//! cap), so normalisation can never make two devices diverge.
//!
//! `entranceSound` is a desktop-only feature (a custom call entrance sound). It rides in this same
//! snapshot; this build has no such feature, so it is carried through opaquely — kept as received,
//! last-writer-wins on its `at`, and written back out unchanged — so a phone publishing the emoji
//! library never erases a desktop's sound from the slot.
use std::collections::{BTreeMap, BTreeSet};

use cl_crypto::encoding::{b64, from_b64, hex};
use cl_store::own::{self, EmojiRow};
use cl_store::repo;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::files;
use super::slot::is_safe_sync_id;
use super::{Applied, Built, OwnSlot, SlotKind};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

pub const SLOT: &str = "personal_emojis";
pub const MAGIC: &str = "CLEMJ1";
pub const LIBRARY_MAX: usize = 100;
pub const MAX_BYTES: usize = 256 * 1024;
pub const MIMES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
/// Tombstones are forgotten after this; matches pin/GIF sync's window.
pub const TOMBSTONE_TTL_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The carried-through entrance sound is kept only up to this serialized size.
const MAX_SOUND_JSON: usize = 8 * 1024 * 1024;
const SUB: &str = "emojis";
pub(crate) const SOUND_META: &str = "own_sync:emoji_entrance_sound";

/// `^p_[0-9a-f]{32}$`
pub fn is_emoji_id(id: &str) -> bool {
    id.len() == 34 && id.starts_with("p_") && id[2..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `^[a-z0-9_]{2,32}$`
pub fn is_emoji_name(n: &str) -> bool {
    (2..=32).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Separators desktop folds into `_`: any whitespace, the dash family, and `-`.
fn is_separator(c: char) -> bool {
    c == '-' || ('\u{2010}'..='\u{2015}').contains(&c) || matches!(c, '\u{2212}' | '\u{fe58}' | '\u{fe63}' | '\u{ff0d}')
        || matches!(c, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}')
}

/// Repair a STORED name that predates the rule into a valid one WITHOUT losing the entry
/// (desktop `repairEmojiName`): separators become single underscores, junk is dropped, edges are
/// trimmed, a name that ends up too short is padded. Deterministic, so two devices repair to the
/// same name and still converge.
pub fn repair_name(raw: &str) -> String {
    if is_emoji_name(raw) {
        return raw.to_owned();
    }
    let mut n = String::new();
    let mut in_sep = false;
    for c in raw.to_lowercase().chars() {
        if is_separator(c) {
            if !in_sep { n.push('_'); }
            in_sep = true;
        } else {
            in_sep = false;
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' { n.push(c); }
        }
    }
    // Collapse `_` runs, trim edges, cap, trim again.
    let mut collapsed = String::new();
    for c in n.chars() {
        if !(c == '_' && collapsed.ends_with('_')) { collapsed.push(c); }
    }
    let mut n: String = collapsed.trim_matches('_').chars().take(32).collect();
    while n.ends_with('_') { n.pop(); }
    if n.len() < 2 {
        n = format!("{n}_emoji").chars().take(32).collect();
    }
    n
}

fn ser_num<S: Serializer>(v: &f64, s: S) -> std::result::Result<S::Ok, S::Error> {
    if v.fract() == 0.0 && v.abs() < 1e15 { s.serialize_i64(*v as i64) } else { s.serialize_f64(*v) }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmojiEntry {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
    /// Position in the library (ascending). Fractional so a move touches one entry.
    #[serde(serialize_with = "ser_num")]
    pub order: f64,
    /// Last modification (add / rename / move), ms. LWW stamp.
    pub at: i64,
    #[serde(rename = "addedAt")]
    pub added_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EmojiState {
    pub entries: Vec<EmojiEntry>,
    pub tombstones: BTreeMap<String, i64>,
}

fn finite(v: &Value) -> Option<f64> {
    v.as_f64().filter(|f| f.is_finite() && f.abs() <= 9_007_199_254_740_991.0)
}

/// Desktop `isValidEntry` after `repairLegacyName`.
pub fn entry_from_json(v: &Value) -> Option<EmojiEntry> {
    entry_from_json_cap(v, MAX_BYTES)
}

/// `entry_from_json` with the library's image cap (My stickers allow 512 KiB).
pub(crate) fn entry_from_json_cap(v: &Value, cap: usize) -> Option<EmojiEntry> {
    let o = v.as_object()?;
    let id = o.get("id")?.as_str().filter(|i| is_emoji_id(i))?.to_owned();
    let raw_name = o.get("name")?.as_str()?;
    let name = if is_emoji_name(raw_name) { raw_name.to_owned() } else { repair_name(raw_name) };
    let mime = o.get("mime")?.as_str().filter(|m| MIMES.contains(m))?.to_owned();
    let animated = o.get("animated")?.as_bool()?;
    let size = finite(o.get("size")?).filter(|s| *s > 0.0 && *s <= cap as f64)?.floor() as i64;
    let order = finite(o.get("order")?)?;
    let at = finite(o.get("at")?)?.floor() as i64;
    let added_at = finite(o.get("addedAt")?)?.floor() as i64;
    Some(EmojiEntry { id, name, mime, animated, size, order, at, added_at })
}

pub(crate) fn by_order(a: &EmojiEntry, b: &EmojiEntry) -> std::cmp::Ordering {
    a.order.partial_cmp(&b.order).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.id.cmp(&b.id))
}

/// Sort, make names unique (later entries get `_2`, `_3` …), trim to the cap. A function of the SET alone.
pub(crate) fn normalise(entries: Vec<EmojiEntry>) -> Vec<EmojiEntry> {
    let mut sorted = entries;
    sorted.sort_by(by_order);
    sorted.truncate(LIBRARY_MAX);
    let mut used = BTreeSet::new();
    sorted
        .into_iter()
        .map(|mut e| {
            let mut name = e.name.clone();
            let mut n = 2;
            while used.contains(&name) {
                let suffix = format!("_{n}");
                name = format!("{}{suffix}", e.name.chars().take(32 - suffix.len()).collect::<String>());
                n += 1;
            }
            used.insert(name.clone());
            e.name = name;
            e
        })
        .collect()
}

/// Coerce an untrusted state to one the merge can trust. Invalid entries are dropped.
pub fn sanitize_state(entries: &Value, tombstones: &Value) -> EmojiState {
    sanitize_state_cap(entries, tombstones, MAX_BYTES)
}

pub(crate) fn sanitize_state_cap(entries: &Value, tombstones: &Value, cap: usize) -> EmojiState {
    let mut seen = BTreeSet::new();
    let list: Vec<EmojiEntry> = entries.as_array().into_iter().flatten().filter_map(|v| entry_from_json_cap(v, cap)).filter(|e| seen.insert(e.id.clone())).collect();
    let tombs = tombstones.as_object().into_iter().flatten().filter(|(id, _)| is_emoji_id(id)).filter_map(|(id, at)| Some((id.clone(), finite(at)?.floor() as i64))).collect();
    EmojiState { entries: normalise(list), tombstones: tombs }
}

/// JavaScript's string form of a number, for the tie-break key.
fn js_num(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e21 { format!("{}", f as i64) } else { format!("{f}") }
}

/// Deterministic pick between two versions of the same entry.
fn newer<'a>(a: &'a EmojiEntry, b: &'a EmojiEntry) -> &'a EmojiEntry {
    if a.at != b.at {
        return if a.at > b.at { a } else { b };
    }
    // Same stamp, different content: any fixed total order will do (desktop compares these strings).
    let (ka, kb) = (format!("{}\u{0}{}", a.name, js_num(a.order)), format!("{}\u{0}{}", b.name, js_num(b.order)));
    if ka.encode_utf16().cmp(kb.encode_utf16()) != std::cmp::Ordering::Less { a } else { b }
}

pub fn same_state(a: &EmojiState, b: &EmojiState) -> bool {
    a.tombstones == b.tombstones
        && a.entries.len() == b.entries.len()
        && a.entries.iter().zip(&b.entries).all(|(x, y)| x.id == y.id && x.name == y.name && x.order == y.order && x.at == y.at && x.mime == y.mime && x.animated == y.animated && x.size == y.size)
}

/// Merge a remote snapshot into the local one. Commutative and idempotent.
pub fn merge_libraries(local: &EmojiState, remote: &EmojiState) -> EmojiState {
    let remote = EmojiState { entries: normalise(remote.entries.clone()), tombstones: remote.tombstones.clone() };
    let l: BTreeMap<&str, &EmojiEntry> = local.entries.iter().map(|e| (e.id.as_str(), e)).collect();
    let r: BTreeMap<&str, &EmojiEntry> = remote.entries.iter().map(|e| (e.id.as_str(), e)).collect();
    let ids: BTreeSet<&str> = l.keys().copied().chain(r.keys().copied()).chain(local.tombstones.keys().map(String::as_str)).chain(remote.tombstones.keys().map(String::as_str)).collect();
    let (mut entries, mut tombstones) = (Vec::new(), BTreeMap::new());
    for id in ids {
        let cand = match (l.get(id), r.get(id)) {
            (Some(a), Some(b)) => Some(newer(a, b)),
            (a, b) => a.or(b).copied(),
        };
        let tomb = [local.tombstones.get(id), remote.tombstones.get(id)].into_iter().flatten().max().copied();
        match (cand, tomb) {
            (Some(c), t) if t.is_none_or(|t| c.at >= t) => entries.push(c.clone()),
            (_, Some(t)) => {
                tombstones.insert(id.to_owned(), t);
            }
            _ => {}
        }
    }
    EmojiState { entries: normalise(entries), tombstones }
}

pub(crate) fn shape(s: &EmojiState) -> (Vec<(String, String, String, i64)>, Vec<(String, i64)>) {
    let c = merge_libraries(&EmojiState::default(), s);
    (c.entries.iter().map(|e| (e.id.clone(), e.name.clone(), js_num(e.order), e.at)).collect(), c.tombstones.into_iter().collect())
}

pub fn prune_tombstones(s: &EmojiState, now: i64) -> EmojiState {
    EmojiState { entries: s.entries.clone(), tombstones: s.tombstones.iter().filter(|(_, at)| now - **at < TOMBSTONE_TTL_MS).map(|(k, v)| (k.clone(), *v)).collect() }
}

// ── local operations (pure) ────────────────────────────────────────────────────────────────

/// A local edit is authoritative the moment it happens: its stamp beats whatever the entry already
/// carries even when this clock runs behind — `max(now, prev + 1)`.
fn stamp(now: i64, prev: Option<i64>) -> i64 {
    match prev { Some(p) if p >= now => p + 1, _ => now }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryError {
    Full,
    DuplicateName,
    InvalidName,
    NotFound,
}

impl LibraryError {
    pub fn message(self) -> &'static str {
        match self {
            LibraryError::Full => "You can have 100 emojis. Remove one first.",
            LibraryError::DuplicateName => "You already have an emoji with that name.",
            LibraryError::InvalidName => "Names are 2 to 32 characters: lowercase letters, numbers and underscores.",
            LibraryError::NotFound => "That emoji is gone.",
        }
    }
}

fn name_taken(s: &EmojiState, name: &str, except: Option<&str>) -> bool {
    s.entries.iter().any(|e| Some(e.id.as_str()) != except && e.name == name)
}

pub struct NewEmoji<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub mime: &'a str,
    pub animated: bool,
    pub size: i64,
}

/// Add at the end. Re-adding an id already present is a no-op success.
pub fn add_entry(s: &EmojiState, m: &NewEmoji<'_>, now: i64) -> std::result::Result<(EmojiState, EmojiEntry), LibraryError> {
    if let Some(e) = s.entries.iter().find(|e| e.id == m.id) {
        return Ok((s.clone(), e.clone()));
    }
    if !is_emoji_name(m.name) { return Err(LibraryError::InvalidName); }
    if s.entries.len() >= LIBRARY_MAX { return Err(LibraryError::Full); }
    if name_taken(s, m.name, None) { return Err(LibraryError::DuplicateName); }
    let max_order = s.entries.iter().map(|e| e.order).fold(-1.0, f64::max);
    // Beat a tombstone for the same id (delete then re-add on a slow clock).
    let at = stamp(now, s.tombstones.get(m.id).copied());
    let entry = EmojiEntry { id: m.id.into(), name: m.name.into(), mime: m.mime.into(), animated: m.animated, size: m.size, order: max_order + 1.0, at, added_at: now };
    let mut tombstones = s.tombstones.clone();
    tombstones.remove(m.id);
    let mut entries = s.entries.clone();
    entries.push(entry.clone());
    Ok((EmojiState { entries: normalise(entries), tombstones }, entry))
}

pub fn rename_entry(s: &EmojiState, id: &str, name: &str, now: i64) -> std::result::Result<EmojiState, LibraryError> {
    let cur = s.entries.iter().find(|e| e.id == id).ok_or(LibraryError::NotFound)?;
    if !is_emoji_name(name) { return Err(LibraryError::InvalidName); }
    if name_taken(s, name, Some(id)) { return Err(LibraryError::DuplicateName); }
    if cur.name == name { return Ok(s.clone()); }
    let entry = EmojiEntry { name: name.into(), at: stamp(now, Some(cur.at)), ..cur.clone() };
    Ok(EmojiState { entries: normalise(s.entries.iter().map(|e| if e.id == id { entry.clone() } else { e.clone() }).collect()), tombstones: s.tombstones.clone() })
}

/// Move `id` so it sits at `to_index` (0-based) in the displayed order.
pub fn move_entry(s: &EmojiState, id: &str, to_index: i64, now: i64) -> std::result::Result<EmojiState, LibraryError> {
    let mut sorted = s.entries.clone();
    sorted.sort_by(by_order);
    let from = sorted.iter().position(|e| e.id == id).ok_or(LibraryError::NotFound)?;
    let to = to_index.clamp(0, sorted.len() as i64 - 1) as usize;
    if to == from { return Ok(s.clone()); }
    let rest: Vec<&EmojiEntry> = sorted.iter().filter(|e| e.id != id).collect();
    let (prev, next) = (to.checked_sub(1).and_then(|i| rest.get(i)), rest.get(to));
    let order = match (prev, next) {
        (Some(p), Some(n)) => (p.order + n.order) / 2.0,
        (Some(p), None) => p.order + 1.0,
        (None, Some(n)) => n.order - 1.0,
        (None, None) => sorted[from].order,
    };
    let cur = &sorted[from];
    let entry = EmojiEntry { order, at: stamp(now, Some(cur.at)), ..cur.clone() };
    Ok(EmojiState { entries: normalise(s.entries.iter().map(|e| if e.id == id { entry.clone() } else { e.clone() }).collect()), tombstones: s.tombstones.clone() })
}

pub fn remove_entry(s: &EmojiState, id: &str, now: i64) -> EmojiState {
    let Some(cur) = s.entries.iter().find(|e| e.id == id) else { return s.clone() };
    let mut tombstones = s.tombstones.clone();
    tombstones.insert(id.to_owned(), stamp(now, Some(cur.at)));
    EmojiState { entries: s.entries.iter().filter(|e| e.id != id).cloned().collect(), tombstones }
}

// ── image bytes ────────────────────────────────────────────────────────────────────────────

/// `p_` + the first 32 hex characters of SHA-256(bytes).
pub fn id_from_bytes(bytes: &[u8]) -> String {
    format!("p_{}", &hex(&Sha256::digest(bytes))[..32])
}

/// Magic-number sniff of the four formats a My Emoji can be.
pub fn sniff_mime(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 8 && b[..4] == [0x89, 0x50, 0x4e, 0x47] { return Some("image/png"); }
    if b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff] { return Some("image/jpeg"); }
    if b.len() >= 6 && b[..4] == [0x47, 0x49, 0x46, 0x38] { return Some("image/gif"); }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some("image/webp"); }
    None
}

pub fn is_animated(b: &[u8], mime: &str) -> bool {
    match mime {
        // Two or more graphic-control extensions = more than one frame.
        "image/gif" => b.windows(2).filter(|w| w == &[0x21, 0xf9]).take(2).count() > 1,
        // VP8X chunk, flags bit 1 = animation.
        "image/webp" => b.len() > 20 && &b[12..16] == b"VP8X" && b[20] & 0x02 != 0,
        // APNG: an acTL chunk before the first IDAT.
        "image/png" => {
            let mut i = 8usize;
            while i + 8 <= b.len() {
                let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
                match &b[i + 4..i + 8] {
                    b"acTL" => return true,
                    b"IDAT" => return false,
                    _ => {}
                }
                i = match i.checked_add(12).and_then(|v| v.checked_add(len)) { Some(n) => n, None => return false };
            }
            false
        }
        _ => false,
    }
}

/// Are these bytes really `entry`? (size cap, image magic agrees with the declared type, and the
/// content hash is the id.)
fn bytes_match(entry: &EmojiEntry, bytes: &[u8]) -> bool {
    bytes_match_cap(entry, bytes, MAX_BYTES)
}

pub(crate) fn bytes_match_cap(entry: &EmojiEntry, bytes: &[u8], cap: usize) -> bool {
    !bytes.is_empty() && bytes.len() <= cap && sniff_mime(bytes) == Some(entry.mime.as_str()) && id_from_bytes(bytes) == entry.id
}

// ── payload ────────────────────────────────────────────────────────────────────────────────

pub struct EmojiRemote {
    pub state: EmojiState,
    files: BTreeMap<String, String>,
    sound: Option<Value>,
}

pub fn decode_payload(json: &str) -> Result<EmojiRemote> {
    let v: Value = serde_json::from_str(json).map_err(|_| SyncError::State("emoji snapshot is not valid JSON".into()))?;
    let Some(o) = v.as_object() else { return Err(SyncError::State("emoji snapshot is not an object".into())) };
    let files = o.get("files").and_then(Value::as_object).into_iter().flatten()
        .filter(|(id, _)| is_emoji_id(id)).filter_map(|(id, b)| b.as_str().filter(|s| !s.is_empty()).map(|s| (id.clone(), s.to_owned()))).collect();
    Ok(EmojiRemote { state: sanitize_state(o.get("entries").unwrap_or(&Value::Null), o.get("tombstones").unwrap_or(&Value::Null)), files, sound: o.get("entranceSound").cloned() })
}

/// The entrance-sound transfer as far as this build checks it: an object with a finite `at` ≥ 0 and
/// either `id: null` (removed) or a string `id` + `b64`. It is never decoded or played here.
pub(crate) fn sound_at(v: &Value) -> Option<f64> {
    let o = v.as_object()?;
    let at = o.get("at").and_then(finite).filter(|a| *a >= 0.0)?;
    let ok = match o.get("id") { Some(Value::Null) => true, Some(Value::String(i)) => !i.is_empty() && o.get("b64").is_some_and(Value::is_string), _ => false };
    ok.then_some(at)
}

// ── native storage ─────────────────────────────────────────────────────────────────────────

fn row_entry(r: &EmojiRow) -> EmojiEntry {
    EmojiEntry { id: r.id.clone(), name: r.name.clone(), mime: r.mime.clone(), animated: r.animated, size: r.size, order: r.order, at: r.at, added_at: r.added_at }
}

fn load(e: &Engine) -> Result<(EmojiState, BTreeMap<String, String>)> {
    let (rows, tombs) = e.with_read(|s| -> cl_store::Result<_> { Ok((own::emojis_all(s.conn())?, own::emoji_tombstones_all(s.conn())?)) })?;
    let keys = rows.iter().map(|r| (r.id.clone(), r.key_b64.clone())).collect();
    Ok((EmojiState { entries: normalise(rows.iter().map(row_entry).collect()), tombstones: tombs.into_iter().collect() }, keys))
}

/// Replace the stored library with `state` (rows and tombstones), inside `c`'s transaction.
fn save(c: &cl_store::rusqlite::Connection, state: &EmojiState, keys: &BTreeMap<String, String>) -> Result<()> {
    let keep: BTreeSet<&str> = state.entries.iter().map(|e| e.id.as_str()).collect();
    for r in own::emojis_all(c)? {
        if !keep.contains(r.id.as_str()) { own::emoji_delete(c, &r.id)?; }
    }
    for en in &state.entries {
        let key = keys.get(&en.id).ok_or_else(|| SyncError::State("emoji has no key".into()))?;
        own::emoji_put(c, &EmojiRow { id: en.id.clone(), name: en.name.clone(), mime: en.mime.clone(), animated: en.animated, size: en.size, order: en.order, at: en.at, added_at: en.added_at, key_b64: key.clone() })?;
    }
    for (id, _) in own::emoji_tombstones_all(c)? {
        if !state.tombstones.contains_key(&id) { own::emoji_tombstone_delete(c, &id)?; }
    }
    for (id, at) in &state.tombstones {
        own::emoji_tombstone_put(c, id, *at)?;
    }
    Ok(())
}

pub struct Emojis;

impl SlotKind for Emojis {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = EmojiState;
    type Remote = EmojiRemote;

    /// What a publish would carry: entries whose image can be read here, plus every tombstone.
    fn local(e: &Engine) -> Result<EmojiState> {
        let (s, _) = load(e)?;
        Ok(EmojiState { entries: s.entries.into_iter().filter(|en| files::has_file(e, SUB, &en.id)).collect(), tombstones: s.tombstones })
    }
    fn is_empty(s: &EmojiState) -> bool {
        s.entries.is_empty() && s.tombstones.is_empty()
    }
    fn merge(a: &EmojiState, b: &EmojiState) -> EmojiState {
        merge_libraries(a, b)
    }
    fn same(a: &EmojiState, b: &EmojiState) -> bool {
        shape(a) == shape(b)
    }
    fn decode(json: &str) -> Result<EmojiRemote> {
        decode_payload(json)
    }

    /// One of our emojis can no longer be read here: the snapshot is where its bytes come back from.
    fn needs_repair(e: &Engine) -> bool {
        load(e).map(|(s, _)| s.entries.iter().any(|en| !files::has_file(e, SUB, &en.id))).unwrap_or(false)
    }

    fn apply(e: &Engine, remote: EmojiRemote) -> Result<Applied<EmojiState>> {
        let _edit = e.own_edit_guard();
        let (local, mut keys) = load(e)?;
        let view_state = remote.state.clone();
        // Image bytes first (before the merged library is persisted), so the library never lists an
        // emoji that cannot render. An entry whose bytes did not arrive, or do not hash to its id,
        // is left out of the merge entirely.
        let mut usable = Vec::new();
        let mut written = BTreeSet::new();
        for entry in &remote.state.entries {
            let b64s = remote.files.get(&entry.id);
            let readable = keys.get(&entry.id).is_some_and(|k| files::open(e, SUB, &entry.id, k).is_ok());
            if readable { usable.push(entry.clone()); continue; }
            let Some(b64s) = b64s.filter(|b| b.len() <= MAX_BYTES / 3 * 4 + 8) else { continue };
            let Some(img) = from_b64(b64s).ok().filter(|img| bytes_match(entry, img)) else { continue };
            if let Ok(key) = files::seal_new(e, SUB, &entry.id, &img) {
                keys.insert(entry.id.clone(), key);
                written.insert(entry.id.clone());
                usable.push(entry.clone());
            }
        }
        let merged = prune_tombstones(&merge_libraries(&local, &EmojiState { entries: usable, tombstones: remote.state.tombstones.clone() }), cl_net::api::now_ms());
        // The entrance sound is carried, never interpreted: the newer `at` replaces the stored copy.
        if let Some(sound) = remote.sound.as_ref().filter(|s| sound_at(s).is_some() && s.to_string().len() <= MAX_SOUND_JSON) {
            let stored_at = e.meta(SOUND_META).ok().flatten().and_then(|j| serde_json::from_str::<Value>(&j).ok()).as_ref().and_then(sound_at);
            if stored_at.is_none_or(|a| sound_at(sound).is_some_and(|b| b > a)) {
                let _ = e.with_store(|s| repo::meta_set(s.conn(), SOUND_META, &sound.to_string()));
            }
        }
        let changed = !same_state(&merged, &local) || !written.is_empty();
        if changed {
            let keep: BTreeSet<&str> = merged.entries.iter().map(|x| x.id.as_str()).collect();
            keys.retain(|id, _| keep.contains(id.as_str()));
            {
                let mut store = e.store.lock().unwrap();
                store.tx(|c| save(c, &merged, &keys).map_err(|er| cl_store::StoreError::Invalid(er.to_string())))?;
            }
            // Bytes go last: a tombstone with the file still on disk is recoverable, the reverse is not.
            for id in local.entries.iter().map(|x| &x.id).chain(written.iter()).filter(|id| !keep.contains(id.as_str())) {
                files::remove(e, SUB, id);
            }
        }
        Ok(Applied { changed, view_state })
    }

    fn build(e: &Engine, now: i64) -> Result<Option<Built<EmojiState>>> {
        let (local, keys) = load(e)?;
        let mut files_b64 = BTreeMap::new();
        for en in &local.entries {
            // Unreadable here: left out (its bytes cannot go in the snapshot).
            if let Some(img) = keys.get(&en.id).and_then(|k| files::open(e, SUB, &en.id, k).ok()).filter(|b| !b.is_empty()) {
                files_b64.insert(en.id.clone(), b64(&img));
            }
        }
        let entries: Vec<EmojiEntry> = local.entries.iter().filter(|en| files_b64.contains_key(&en.id)).cloned().collect();
        let mut payload = json!({ "v": 1, "writtenAt": now, "entries": entries, "tombstones": local.tombstones, "files": files_b64 });
        if let Some(sound) = e.meta(SOUND_META).ok().flatten().and_then(|j| serde_json::from_str::<Value>(&j).ok()) {
            payload["entranceSound"] = sound;
        }
        Ok(Some(Built { payload_json: payload.to_string(), state: EmojiState { entries, tombstones: local.tombstones } }))
    }
}

/// A My Emoji, as the apps list it.
#[derive(Clone, Debug, PartialEq)]
pub struct MyEmoji {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
    pub order: f64,
}

fn my_emoji(en: &EmojiEntry) -> MyEmoji {
    MyEmoji { id: en.id.clone(), name: en.name.clone(), mime: en.mime.clone(), animated: en.animated, size: en.size, order: en.order }
}

impl Engine {
    fn emoji_commit(&self, state: &EmojiState, keys: &BTreeMap<String, String>) -> Result<()> {
        {
            let mut store = self.store.lock().unwrap();
            store.tx(|c| save(c, state, keys).map_err(|er| cl_store::StoreError::Invalid(er.to_string())))?;
        }
        self.emit(EngineEvent::OwnDataChanged(SLOT.to_owned()));
        self.own_sync_changed(OwnSlot::Emojis);
        Ok(())
    }

    /// My Emojis in display order.
    pub fn my_emojis(&self) -> Vec<MyEmoji> {
        load(self).map(|(s, _)| s.entries.iter().map(my_emoji).collect()).unwrap_or_default()
    }

    /// Add an emoji from finished image bytes (PNG, JPEG, WebP or GIF, at most 256 KB — the UI
    /// resizes to about 128 px first, as desktop does). The id is the content hash, so adding the
    /// same image twice returns the existing emoji.
    pub fn add_my_emoji(&self, name: &str, bytes: &[u8]) -> Result<MyEmoji> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err(SyncError::State("That image is too large for an emoji (256 KB at most).".into()));
        }
        let mime = sniff_mime(bytes).ok_or_else(|| SyncError::State("Emoji must be a PNG, JPEG, WebP or GIF image.".into()))?;
        let id = id_from_bytes(bytes);
        let name = name.trim().to_lowercase();
        // Explicit images (D3a, desktop `PersonalEmojis.add` choke point): refused at Porn + Hentai >= 0.6 on this device, unless the
        // same bytes are already in the library (checked when they were added).
        if !self.my_emojis().iter().any(|m| m.id == id) && self.explicit_shared_refused_blocking(bytes) {
            return Err(SyncError::State(crate::explicit::copy::asset_refusal(&[name.clone()], "emoji")));
        }
        let _edit = self.own_edit_guard();
        let (state, mut keys) = load(self)?;
        let new = NewEmoji { id: &id, name: &name, mime, animated: is_animated(bytes, mime), size: bytes.len() as i64 };
        let (next, entry) = add_entry(&state, &new, cl_net::api::now_ms()).map_err(|er| SyncError::State(er.message().into()))?;
        if !keys.contains_key(&id) || !files::has_file(self, SUB, &id) {
            keys.insert(id.clone(), files::seal_new(self, SUB, &id, bytes)?);
        }
        if let Err(err) = self.emoji_commit(&next, &keys) {
            if !state.entries.iter().any(|x| x.id == id) { files::remove(self, SUB, &id); }
            return Err(err);
        }
        Ok(my_emoji(&entry))
    }

    pub fn rename_my_emoji(&self, id: &str, name: &str) -> Result<()> {
        let _edit = self.own_edit_guard();
        let (state, keys) = load(self)?;
        let next = rename_entry(&state, id, name.trim(), cl_net::api::now_ms()).map_err(|er| SyncError::State(er.message().into()))?;
        if same_state(&next, &state) { return Ok(()); }
        self.emoji_commit(&next, &keys)
    }

    /// Move an emoji so it sits at `to_index` (0-based) in the displayed order.
    pub fn move_my_emoji(&self, id: &str, to_index: u32) -> Result<()> {
        let _edit = self.own_edit_guard();
        let (state, keys) = load(self)?;
        let next = move_entry(&state, id, to_index as i64, cl_net::api::now_ms()).map_err(|er| SyncError::State(er.message().into()))?;
        if same_state(&next, &state) { return Ok(()); }
        self.emoji_commit(&next, &keys)
    }

    /// Remove an emoji. A tombstone records it so the removal survives a sync; the file goes last.
    pub fn remove_my_emoji(&self, id: &str) -> Result<()> {
        let _edit = self.own_edit_guard();
        let (state, mut keys) = load(self)?;
        let next = remove_entry(&state, id, cl_net::api::now_ms());
        if same_state(&next, &state) { return Ok(()); }
        keys.remove(id);
        self.emoji_commit(&next, &keys)?;
        files::remove(self, SUB, id);
        Ok(())
    }

    /// The decrypted image of an emoji, with its MIME type.
    pub fn my_emoji_bytes(&self, id: &str) -> Result<(Vec<u8>, String)> {
        if !is_emoji_id(id) || !is_safe_sync_id(id) {
            return Err(SyncError::State("No such emoji.".into()));
        }
        let (state, keys) = load(self)?;
        let en = state.entries.iter().find(|x| x.id == id).ok_or_else(|| SyncError::State("No such emoji.".into()))?;
        let key = keys.get(id).ok_or_else(|| SyncError::State("No such emoji.".into()))?;
        Ok((files::open(self, SUB, id, key)?, en.mime.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID_A: &str = "p_0123456789abcdef0123456789abcdef";
    const ID_B: &str = "p_fedcba9876543210fedcba9876543210";

    fn en(id: &str, name: &str, order: f64, at: i64) -> EmojiEntry {
        EmojiEntry { id: id.into(), name: name.into(), mime: "image/png".into(), animated: false, size: 100, order, at, added_at: 1 }
    }
    fn st(entries: Vec<EmojiEntry>, tombs: &[(&str, i64)]) -> EmojiState {
        EmojiState { entries: normalise(entries), tombstones: tombs.iter().map(|(k, v)| ((*k).into(), *v)).collect() }
    }

    #[test]
    fn newest_edit_wins_and_a_newer_tombstone_deletes() {
        let a = st(vec![en(ID_A, "heart", 0.0, 10)], &[]);
        let renamed = st(vec![en(ID_A, "red_heart", 0.0, 20)], &[]);
        let m = merge_libraries(&a, &renamed);
        assert_eq!(m, merge_libraries(&renamed, &a));
        assert_eq!(m.entries[0].name, "red_heart");
        let deleted = st(vec![], &[(ID_A, 30)]);
        assert!(merge_libraries(&m, &deleted).entries.is_empty());
        assert_eq!(merge_libraries(&m, &deleted).tombstones[ID_A], 30);
        // Re-added after the delete: the entry (at 40) beats the tombstone (30).
        let readd = st(vec![en(ID_A, "heart", 0.0, 40)], &[]);
        assert_eq!(merge_libraries(&deleted, &readd).entries.len(), 1);
        assert!(merge_libraries(&deleted, &readd).tombstones.is_empty());
        // Exact tie keeps the entry.
        let tie = st(vec![en(ID_A, "heart", 0.0, 30)], &[]);
        assert_eq!(merge_libraries(&deleted, &tie).entries.len(), 1);
    }

    #[test]
    fn names_are_made_unique_deterministically_and_the_cap_holds() {
        let m = merge_libraries(&st(vec![en(ID_A, "same", 0.0, 1)], &[]), &st(vec![en(ID_B, "same", 1.0, 1)], &[]));
        assert_eq!(m.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["same", "same_2"]);
        assert_eq!(m, merge_libraries(&st(vec![en(ID_B, "same", 1.0, 1)], &[]), &st(vec![en(ID_A, "same", 0.0, 1)], &[])));
        let many: Vec<EmojiEntry> = (0..130).map(|i| en(&format!("p_{i:032x}"), &format!("e{i}"), i as f64, 1)).collect();
        assert_eq!(normalise(many).len(), LIBRARY_MAX);
        let long = normalise(vec![en(ID_A, &"x".repeat(32), 0.0, 1), en(ID_B, &"x".repeat(32), 1.0, 1)]);
        assert_eq!(long[1].name.len(), 32, "the suffix replaces the tail instead of overflowing");
        assert!(long[1].name.ends_with("_2"));
    }

    #[test]
    fn merge_is_commutative_idempotent_and_associative() {
        let a = st(vec![en(ID_A, "a", 0.0, 5)], &[(ID_B, 3)]);
        let b = st(vec![en(ID_B, "b", 1.0, 4)], &[]);
        let c = st(vec![en(ID_A, "a2", 0.0, 6)], &[(ID_B, 9)]);
        assert_eq!(merge_libraries(&a, &b), merge_libraries(&b, &a));
        assert_eq!(merge_libraries(&a, &a), a);
        assert_eq!(merge_libraries(&merge_libraries(&a, &b), &c), merge_libraries(&a, &merge_libraries(&b, &c)));
    }

    #[test]
    fn legacy_names_are_repaired_not_dropped() {
        for (raw, want) in [("Red Heart", "red_heart"), ("red-heart", "red_heart"), ("  x ", "x_emoji"), ("a", "a_emoji"), ("😀😀", "_emoji"), ("__a__b__", "__a__b__"), ("a - b", "a_b"), ("ok_name", "ok_name")] {
            assert_eq!(repair_name(raw), want, "{raw:?}");
            assert!(is_emoji_name(&repair_name(raw)));
        }
        assert!(is_emoji_name(&repair_name(&"a b ".repeat(30))));
        let v = json!([{ "id": ID_A, "name": "Red Heart", "mime": "image/png", "animated": false, "size": 10, "order": 0, "at": 1, "addedAt": 1 }]);
        assert_eq!(sanitize_state(&v, &Value::Null).entries[0].name, "red_heart");
    }

    #[test]
    fn hostile_entries_are_dropped() {
        let ok = json!({ "id": ID_A, "name": "good", "mime": "image/png", "animated": false, "size": 10, "order": 0, "at": 1, "addedAt": 1 });
        let with = |k: &str, v: Value| { let mut o = ok.clone(); o[k] = v; o };
        let bad = vec![
            with("id", json!("p_zz")), with("id", json!("../../x")), with("id", json!(ID_A.to_uppercase())),
            with("mime", json!("image/svg+xml")), with("mime", json!("text/html")), with("animated", json!("no")),
            with("size", json!(0)), with("size", json!(MAX_BYTES + 1)), with("size", json!(-3)), with("size", json!("5")),
            with("order", json!(null)), with("at", json!("1")), with("addedAt", json!(null)), json!(5), json!(null), json!([]),
        ];
        assert_eq!(sanitize_state(&json!(bad), &Value::Null).entries.len(), 0);
        let dup = sanitize_state(&json!([ok.clone(), ok.clone()]), &json!({ ID_B: 5, "nope": 5, "p_x": 1, ID_A: "x" }));
        assert_eq!(dup.entries.len(), 1, "duplicate ids collapse");
        assert_eq!(dup.tombstones.keys().cloned().collect::<Vec<_>>(), vec![ID_B.to_string()]);
        assert!(sanitize_state(&json!("x"), &json!([1])).entries.is_empty());
    }

    #[test]
    fn local_edits_beat_the_ledger_on_a_slow_clock_and_obey_the_rules() {
        let s = st(vec![en(ID_A, "a", 0.0, 1000)], &[]);
        let r = rename_entry(&s, ID_A, "renamed", 10).unwrap();
        assert_eq!(r.entries[0].at, 1001);
        assert_eq!(rename_entry(&s, ID_A, "BAD NAME", 10).unwrap_err(), LibraryError::InvalidName);
        assert_eq!(rename_entry(&s, "p_00000000000000000000000000000000", "x_y", 10).unwrap_err(), LibraryError::NotFound);
        let two = add_entry(&s, &NewEmoji { id: ID_B, name: "b", mime: "image/png", animated: false, size: 5 }, 5);
        assert_eq!(two.unwrap_err(), LibraryError::InvalidName, "one character is too short");
        let (two, e2) = add_entry(&s, &NewEmoji { id: ID_B, name: "bb", mime: "image/png", animated: false, size: 5 }, 5).unwrap();
        assert_eq!(e2.order, 1.0);
        assert_eq!(add_entry(&two, &NewEmoji { id: "p_11111111111111111111111111111111", name: "bb", mime: "image/png", animated: false, size: 5 }, 5).unwrap_err(), LibraryError::DuplicateName);
        // Delete then re-add on a slow clock still beats the tombstone.
        let removed = remove_entry(&two, ID_B, 2000);
        assert_eq!(removed.tombstones[ID_B], 2000);
        let (back, _) = add_entry(&removed, &NewEmoji { id: ID_B, name: "bb", mime: "image/png", animated: false, size: 5 }, 10).unwrap();
        assert!(back.tombstones.is_empty() && back.entries.iter().find(|e| e.id == ID_B).unwrap().at == 2001);
        // Move: between neighbours takes the midpoint.
        let three = add_entry(&two, &NewEmoji { id: "p_22222222222222222222222222222222", name: "cc", mime: "image/png", animated: false, size: 5 }, 6).unwrap().0;
        let moved = move_entry(&three, "p_22222222222222222222222222222222", 1, 7).unwrap();
        assert_eq!(moved.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["a", "cc", "bb"]);
        assert_eq!(moved.entries[1].order, 0.5);
        // Library cap.
        let full: Vec<EmojiEntry> = (0..LIBRARY_MAX).map(|i| en(&format!("p_{i:032x}"), &format!("e{i}"), i as f64, 1)).collect();
        assert_eq!(add_entry(&st(full, &[]), &NewEmoji { id: ID_A, name: "zz", mime: "image/png", animated: false, size: 5 }, 5).unwrap_err(), LibraryError::Full);
    }

    #[test]
    fn image_bytes_must_hash_to_their_id() {
        let png: Vec<u8> = [&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a][..], b"pretend image data"].concat();
        let id = id_from_bytes(&png);
        assert!(is_emoji_id(&id));
        let e = EmojiEntry { id: id.clone(), ..en(&id, "pic", 0.0, 1) };
        assert!(bytes_match(&e, &png));
        let mut tampered = png.clone();
        tampered.push(0);
        assert!(!bytes_match(&e, &tampered), "different bytes, different hash");
        assert!(!bytes_match(&EmojiEntry { mime: "image/gif".into(), ..e.clone() }, &png), "declared type must agree with the bytes");
        assert!(!bytes_match(&e, &[]));
        let big = vec![0x89u8; MAX_BYTES + 1];
        assert!(!bytes_match(&e, &big));
        assert_eq!(sniff_mime(b"<svg></svg>"), None);
        assert_eq!(sniff_mime(b"GIF89a.."), Some("image/gif"));
    }

    #[test]
    fn animation_detection_matches_desktop() {
        let still_gif = b"GIF89a\x00\x00\x21\xf9\x04".to_vec();
        let anim_gif = [&still_gif[..], &[0x21, 0xf9, 0x04][..]].concat();
        assert!(!is_animated(&still_gif, "image/gif") && is_animated(&anim_gif, "image/gif"));
        let mut webp = b"RIFF\0\0\0\0WEBPVP8X\0\0\0\0\0\0\0\0\0\0\0\0\0\0".to_vec();
        assert!(!is_animated(&webp, "image/webp"));
        webp[20] = 0x02;
        assert!(is_animated(&webp, "image/webp"));
        let mut apng = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
        apng.extend_from_slice(&[0, 0, 0, 0]);
        apng.extend_from_slice(b"acTL");
        apng.extend_from_slice(&[0, 0, 0, 0]);
        assert!(is_animated(&apng, "image/png"));
        // A hostile chunk length must not overflow or loop.
        let mut evil = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0xff, 0xff, 0xff, 0xff];
        evil.extend_from_slice(b"junk");
        assert!(!is_animated(&evil, "image/png"));
    }

    #[test]
    fn payload_matches_desktops_shape_and_carries_the_sound_through() {
        let desktop = json!({
            "v": 1, "writtenAt": 1790000000000i64,
            "entries": [{ "id": ID_A, "name": "heart", "mime": "image/png", "animated": false, "size": 120, "order": 0, "at": 1789999999000i64, "addedAt": 1789999990000i64 }],
            "tombstones": { ID_B: 1789999900000i64 },
            "files": { ID_A: "iVBORw0KGgo=" },
            "entranceSound": { "v": 1, "id": "abc", "at": 5, "durationMs": 900, "b64": "AAAA" }
        }).to_string();
        let r = decode_payload(&desktop).unwrap();
        assert_eq!(r.state.entries.len(), 1);
        assert_eq!(r.state.tombstones[ID_B], 1789999900000);
        assert_eq!(r.files.len(), 1);
        assert_eq!(sound_at(r.sound.as_ref().unwrap()), Some(5.0));
        // An entry serialises with an integer `order`, as JavaScript writes it.
        assert!(serde_json::to_string(&r.state.entries[0]).unwrap().contains("\"order\":0,"));
        assert!(sound_at(&json!({ "at": 1, "id": "x" })).is_none(), "a sound with no bytes is not carried");
        assert!(sound_at(&json!({ "at": -1, "id": null })).is_none());
        assert!(sound_at(&json!({ "at": 3, "id": null })).is_some());
        for bad in ["", "x", "[]", "5"] {
            assert!(decode_payload(bad).is_err());
        }
    }
}

// ── backups (desktop vault `emojiLibrary` / `emojiIndex` / `emojiKeys` / `entranceSound` + `emoji:<id>`) ──

impl Engine {
    /// The library as a backup carries it. `emoji:<id>` is the sealed `.enc` file untouched; the key
    /// goes in `emojiKeys`; `emojiIndex` is `{ s: size, m: mime, a: animated 0/1, n: name }`.
    pub(crate) fn emoji_backup_export(&self) -> Result<(Value, Value, Value, Vec<(String, std::path::PathBuf)>)> {
        let (state, keys) = load(self)?;
        let (mut entries, mut index, mut kmap, mut blobs) = (Vec::new(), serde_json::Map::new(), serde_json::Map::new(), Vec::new());
        for en in &state.entries {
            let (Some(key), Some(path)) = (keys.get(&en.id), files::file_path(self, SUB, &en.id)) else { continue };
            index.insert(en.id.clone(), json!({ "s": en.size, "m": en.mime, "a": u8::from(en.animated), "n": en.name }));
            kmap.insert(en.id.clone(), Value::String(key.clone()));
            blobs.push((format!("emoji:{}", en.id), path));
            entries.push(en.clone());
        }
        Ok((json!({ "entries": entries, "tombstones": state.tombstones }), Value::Object(index), Value::Object(kmap), blobs))
    }

    /// The entrance sound (`{ at, id, b64 }` or a removal tombstone), as stored.
    pub(crate) fn entrance_sound_export(&self) -> Option<Value> {
        self.meta(SOUND_META).ok().flatten().and_then(|j| serde_json::from_str::<Value>(&j).ok())
    }

    pub(crate) fn entrance_sound_import(&self, sound: &Value) {
        if sound_at(sound).is_none() || sound.to_string().len() > MAX_SOUND_JSON { return; }
        let stored_at = self.entrance_sound_export().as_ref().and_then(sound_at);
        if stored_at.is_none_or(|a| sound_at(sound).is_some_and(|b| b > a)) {
            let _ = self.with_store(|s| repo::meta_set(s.conn(), SOUND_META, &sound.to_string()));
        }
    }

    /// Restore a backup's emojis: merge the library (restoring onto a device that has emojis never
    /// drops them), keep an image only if its sealed file opens with the backup's key AND hashes to
    /// its id. `sealed`: id → `.enc` bytes from `emoji:<id>`.
    pub(crate) fn emoji_backup_restore(&self, library: &Value, keys: &Value, sealed: &BTreeMap<String, Vec<u8>>) -> Result<bool> {
        let remote = sanitize_state(library.get("entries").unwrap_or(&Value::Null), library.get("tombstones").unwrap_or(&Value::Null));
        let _edit = self.own_edit_guard();
        let (local, mut local_keys) = load(self)?;
        let (mut usable, mut written) = (Vec::new(), BTreeSet::new());
        for entry in &remote.entries {
            if local_keys.contains_key(&entry.id) && files::has_file(self, SUB, &entry.id) { usable.push(entry.clone()); continue; }
            let (Some(key), Some(bytes)) = (keys.get(&entry.id).and_then(Value::as_str), sealed.get(&entry.id)) else { continue };
            let Ok(plain) = files::open_sealed(bytes, key) else { continue };
            if !bytes_match(entry, &plain) { continue; }
            if files::write_sealed(self, SUB, &entry.id, bytes).is_ok() {
                local_keys.insert(entry.id.clone(), key.to_owned());
                written.insert(entry.id.clone());
                usable.push(entry.clone());
            }
        }
        let merged = prune_tombstones(&merge_libraries(&local, &EmojiState { entries: usable, tombstones: remote.tombstones.clone() }), cl_net::api::now_ms());
        let changed = !same_state(&merged, &local) || !written.is_empty();
        if changed {
            let keep: BTreeSet<&str> = merged.entries.iter().map(|x| x.id.as_str()).collect();
            local_keys.retain(|id, _| keep.contains(id.as_str()));
            {
                let mut store = self.store.lock().unwrap();
                store.tx(|c| save(c, &merged, &local_keys).map_err(|er| cl_store::StoreError::Invalid(er.to_string())))?;
            }
            for id in written.iter().filter(|id| !keep.contains(id.as_str())) { files::remove(self, SUB, id); }
            self.emit(EngineEvent::OwnDataChanged(SLOT.to_owned()));
        }
        Ok(changed)
    }
}
