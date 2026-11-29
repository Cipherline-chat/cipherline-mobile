//! `personal_stickers` (magic `CLSTK1`) — the My stickers library across your devices (desktop
//! `personalStickers()` in `utils/personalEmoji/service.ts`, sync env `services/personalStickerSyncEnv.ts`).
//!
//! It is the My Emojis library (`emojis.rs`) with its own slot, its own tables (migration 19) and a larger
//! image cap (512 KiB, `STICKER_MAX_BYTES`): the entry shape, the merge and the normalisation are the emoji
//! ones, reused unchanged (`EmojiState` / `merge_libraries`), so two devices converge exactly as emoji
//! libraries do. Payload: `{"v":1,"writtenAt":ms,"entries":[…],"tombstones":{id:at},"files":{id:b64(image)}}`.
//! An entry's id is `p_` + the first 32 hex of SHA-256(image bytes), so the id proves the bytes. There is no
//! entrance sound in this slot.
use std::collections::{BTreeMap, BTreeSet};

use cl_crypto::encoding::{b64, from_b64};
use cl_store::own::{self, EmojiRow};
use serde_json::{json, Value};

use super::emojis::{
    add_entry, bytes_match_cap, id_from_bytes, is_animated, is_emoji_id, is_emoji_name, merge_libraries, move_entry, normalise, prune_tombstones,
    remove_entry, rename_entry, sanitize_state_cap, shape, sniff_mime, EmojiEntry, EmojiState, LibraryError, NewEmoji,
};
use super::files;
use super::slot::is_safe_sync_id;
use super::{Applied, Built, OwnSlot, SlotKind};
use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

pub const SLOT: &str = "personal_stickers";
pub const MAGIC: &str = "CLSTK1";
/// `STICKER_MAX_BYTES` (packages/shared/stickers.ts).
pub const MAX_BYTES: usize = 512 * 1024;
/// `PERSONAL_STICKER_LIBRARY_MAX`.
pub const LIBRARY_MAX: usize = 100;
const SUB: &str = "stickers";

fn load(e: &Engine) -> Result<(EmojiState, BTreeMap<String, String>)> {
    let (rows, tombs) = e.with_read(|s| -> cl_store::Result<_> { Ok((own::stickers_all(s.conn())?, own::sticker_tombstones_all(s.conn())?)) })?;
    let keys = rows.iter().map(|r| (r.id.clone(), r.key_b64.clone())).collect();
    let entries = rows.iter().map(|r| EmojiEntry { id: r.id.clone(), name: r.name.clone(), mime: r.mime.clone(), animated: r.animated, size: r.size, order: r.order, at: r.at, added_at: r.added_at }).collect();
    Ok((EmojiState { entries: normalise(entries), tombstones: tombs.into_iter().collect() }, keys))
}

/// Replace the stored library with `state` (rows and tombstones), inside `c`'s transaction.
fn save(c: &cl_store::rusqlite::Connection, state: &EmojiState, keys: &BTreeMap<String, String>) -> Result<()> {
    let keep: BTreeSet<&str> = state.entries.iter().map(|e| e.id.as_str()).collect();
    for r in own::stickers_all(c)? {
        if !keep.contains(r.id.as_str()) { own::sticker_delete(c, &r.id)?; }
    }
    for en in &state.entries {
        let key = keys.get(&en.id).ok_or_else(|| SyncError::State("sticker has no key".into()))?;
        own::sticker_put(c, &EmojiRow { id: en.id.clone(), name: en.name.clone(), mime: en.mime.clone(), animated: en.animated, size: en.size, order: en.order, at: en.at, added_at: en.added_at, key_b64: key.clone() })?;
    }
    for (id, _) in own::sticker_tombstones_all(c)? {
        if !state.tombstones.contains_key(&id) { own::sticker_tombstone_delete(c, &id)?; }
    }
    for (id, at) in &state.tombstones {
        own::sticker_tombstone_put(c, id, *at)?;
    }
    Ok(())
}

pub struct StickerRemote {
    pub state: EmojiState,
    files: BTreeMap<String, String>,
}

pub fn decode_payload(json: &str) -> Result<StickerRemote> {
    let v: Value = serde_json::from_str(json).map_err(|_| SyncError::State("sticker snapshot is not valid JSON".into()))?;
    let Some(o) = v.as_object() else { return Err(SyncError::State("sticker snapshot is not an object".into())) };
    let files = o.get("files").and_then(Value::as_object).into_iter().flatten()
        .filter(|(id, _)| is_emoji_id(id)).filter_map(|(id, b)| b.as_str().filter(|s| !s.is_empty()).map(|s| (id.clone(), s.to_owned()))).collect();
    Ok(StickerRemote { state: sanitize_state_cap(o.get("entries").unwrap_or(&Value::Null), o.get("tombstones").unwrap_or(&Value::Null), MAX_BYTES), files })
}

pub struct Stickers;

impl SlotKind for Stickers {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = EmojiState;
    type Remote = StickerRemote;

    fn local(e: &Engine) -> Result<EmojiState> {
        let (s, _) = load(e)?;
        Ok(EmojiState { entries: s.entries.into_iter().filter(|en| files::has_file(e, SUB, &en.id)).collect(), tombstones: s.tombstones })
    }
    fn is_empty(s: &EmojiState) -> bool { s.entries.is_empty() && s.tombstones.is_empty() }
    fn merge(a: &EmojiState, b: &EmojiState) -> EmojiState { merge_libraries(a, b) }
    fn same(a: &EmojiState, b: &EmojiState) -> bool { shape(a) == shape(b) }
    fn decode(json: &str) -> Result<StickerRemote> { decode_payload(json) }

    fn needs_repair(e: &Engine) -> bool {
        load(e).map(|(s, _)| s.entries.iter().any(|en| !files::has_file(e, SUB, &en.id))).unwrap_or(false)
    }

    fn apply(e: &Engine, remote: StickerRemote) -> Result<Applied<EmojiState>> {
        let _edit = e.own_edit_guard();
        let (local, mut keys) = load(e)?;
        let view_state = remote.state.clone();
        // Image bytes first, so the library never lists a sticker that cannot render; an entry whose bytes did not
        // arrive, or do not hash to its id, is left out of the merge entirely.
        let mut usable = Vec::new();
        let mut written = BTreeSet::new();
        for entry in &remote.state.entries {
            let readable = keys.get(&entry.id).is_some_and(|k| files::open(e, SUB, &entry.id, k).is_ok());
            if readable { usable.push(entry.clone()); continue; }
            let Some(b64s) = remote.files.get(&entry.id).filter(|b| b.len() <= MAX_BYTES / 3 * 4 + 8) else { continue };
            let Some(img) = from_b64(b64s).ok().filter(|img| bytes_match_cap(entry, img, MAX_BYTES)) else { continue };
            if let Ok(key) = files::seal_new(e, SUB, &entry.id, &img) {
                keys.insert(entry.id.clone(), key);
                written.insert(entry.id.clone());
                usable.push(entry.clone());
            }
        }
        let merged = prune_tombstones(&merge_libraries(&local, &EmojiState { entries: usable, tombstones: remote.state.tombstones.clone() }), cl_net::api::now_ms());
        let changed = shape(&merged) != shape(&local) || !written.is_empty();
        if changed {
            let keep: BTreeSet<&str> = merged.entries.iter().map(|x| x.id.as_str()).collect();
            keys.retain(|id, _| keep.contains(id.as_str()));
            {
                let mut store = e.store.lock().unwrap();
                store.tx(|c| save(c, &merged, &keys).map_err(|er| cl_store::StoreError::Invalid(er.to_string())))?;
            }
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
            if let Some(img) = keys.get(&en.id).and_then(|k| files::open(e, SUB, &en.id, k).ok()).filter(|b| !b.is_empty()) {
                files_b64.insert(en.id.clone(), b64(&img));
            }
        }
        let entries: Vec<EmojiEntry> = local.entries.iter().filter(|en| files_b64.contains_key(&en.id)).cloned().collect();
        let payload = json!({ "v": 1, "writtenAt": now, "entries": entries, "tombstones": local.tombstones, "files": files_b64 });
        Ok(Some(Built { payload_json: payload.to_string(), state: EmojiState { entries, tombstones: local.tombstones } }))
    }
}

/// A My sticker, as the apps list it.
#[derive(Clone, Debug, PartialEq)]
pub struct MySticker {
    pub id: String,
    pub name: String,
    pub mime: String,
    pub animated: bool,
    pub size: i64,
    pub order: f64,
}

fn my_sticker(en: &EmojiEntry) -> MySticker {
    MySticker { id: en.id.clone(), name: en.name.clone(), mime: en.mime.clone(), animated: en.animated, size: en.size, order: en.order }
}

fn library_error(er: LibraryError) -> SyncError {
    SyncError::State(match er {
        LibraryError::Full => format!("My stickers is full ({LIBRARY_MAX} max). Remove one first."),
        LibraryError::DuplicateName => "You already have a sticker with that name.".into(),
        LibraryError::InvalidName => "Names are 2 to 32 characters: lowercase letters, numbers and underscores.".into(),
        LibraryError::NotFound => "That sticker is gone.".into(),
    })
}

impl Engine {
    fn sticker_commit(&self, state: &EmojiState, keys: &BTreeMap<String, String>) -> Result<()> {
        {
            let mut store = self.store.lock().unwrap();
            store.tx(|c| save(c, state, keys).map_err(|er| cl_store::StoreError::Invalid(er.to_string())))?;
        }
        self.emit(EngineEvent::OwnDataChanged(SLOT.to_owned()));
        self.own_sync_changed(OwnSlot::Stickers);
        Ok(())
    }

    /// My stickers in display order.
    pub fn my_stickers(&self) -> Vec<MySticker> {
        load(self).map(|(s, _)| s.entries.iter().map(my_sticker).collect()).unwrap_or_default()
    }

    /// Add a sticker from finished image bytes (PNG, JPEG, WebP or GIF, at most 512 KiB). The id is the content hash, so
    /// adding the same image twice returns the existing sticker.
    pub fn add_my_sticker(&self, name: &str, bytes: &[u8]) -> Result<MySticker> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err(SyncError::State("That image is too large for a sticker (512 KB at most).".into()));
        }
        let mime = sniff_mime(bytes).ok_or_else(|| SyncError::State("Stickers must be a PNG, JPEG, WebP or GIF image.".into()))?;
        let id = id_from_bytes(bytes);
        // Explicit images (D3a): a sticker is shown to everyone who sees it; refused at Porn + Hentai >= 0.6 on this device. Already in
        // the library (the same bytes) = already checked, so a re-add of an existing sticker never re-scores.
        if !self.my_stickers().iter().any(|m| m.id == id) && self.explicit_shared_refused_blocking(bytes) {
            return Err(SyncError::State(crate::explicit::copy::asset_refusal(&[name.trim().to_owned()], "sticker")));
        }
        let name = name.trim().to_lowercase();
        let _edit = self.own_edit_guard();
        let (state, mut keys) = load(self)?;
        let new = NewEmoji { id: &id, name: &name, mime, animated: is_animated(bytes, mime), size: bytes.len() as i64 };
        let (next, entry) = add_entry(&state, &new, cl_net::api::now_ms()).map_err(library_error)?;
        if !keys.contains_key(&id) || !files::has_file(self, SUB, &id) {
            keys.insert(id.clone(), files::seal_new(self, SUB, &id, bytes)?);
        }
        if let Err(err) = self.sticker_commit(&next, &keys) {
            if !state.entries.iter().any(|x| x.id == id) { files::remove(self, SUB, &id); }
            return Err(err);
        }
        Ok(my_sticker(&entry))
    }

    pub fn rename_my_sticker(&self, id: &str, name: &str) -> Result<()> {
        let _edit = self.own_edit_guard();
        let (state, keys) = load(self)?;
        let next = rename_entry(&state, id, name.trim(), cl_net::api::now_ms()).map_err(library_error)?;
        if shape(&next) == shape(&state) { return Ok(()); }
        self.sticker_commit(&next, &keys)
    }

    pub fn move_my_sticker(&self, id: &str, to_index: u32) -> Result<()> {
        let _edit = self.own_edit_guard();
        let (state, keys) = load(self)?;
        let next = move_entry(&state, id, to_index as i64, cl_net::api::now_ms()).map_err(library_error)?;
        if shape(&next) == shape(&state) { return Ok(()); }
        self.sticker_commit(&next, &keys)
    }

    /// Remove a sticker. A tombstone records it so the removal survives a sync; the file goes last.
    pub fn remove_my_sticker(&self, id: &str) -> Result<()> {
        let _edit = self.own_edit_guard();
        let (state, mut keys) = load(self)?;
        let next = remove_entry(&state, id, cl_net::api::now_ms());
        if shape(&next) == shape(&state) && next.entries.len() == state.entries.len() { return Ok(()); }
        keys.remove(id);
        self.sticker_commit(&next, &keys)?;
        files::remove(self, SUB, id);
        Ok(())
    }

    /// The decrypted image of one of My stickers, with its MIME type.
    pub fn my_sticker_bytes(&self, id: &str) -> Result<(Vec<u8>, String)> {
        if !is_emoji_id(id) || !is_safe_sync_id(id) {
            return Err(SyncError::State("No such sticker.".into()));
        }
        let (state, keys) = load(self)?;
        let en = state.entries.iter().find(|x| x.id == id).ok_or_else(|| SyncError::State("No such sticker.".into()))?;
        let key = keys.get(id).ok_or_else(|| SyncError::State("No such sticker.".into()))?;
        Ok((files::open(self, SUB, id, key)?, en.mime.clone()))
    }
}

impl Engine {
    /// The library as a backup carries it (desktop `vault.stickerLibrary`): the images ride as the same `emoji:<id>` records
    /// My Emojis uses, so a vault holds one copy of a picture that is both an emoji and a sticker. Returns
    /// (`stickerLibrary`, per-id index `{s,m,a,n}`, per-id keys, blob files).
    pub(crate) fn sticker_backup_export(&self) -> Result<(Value, serde_json::Map<String, Value>, serde_json::Map<String, Value>, Vec<(String, std::path::PathBuf)>)> {
        let (state, keys) = load(self)?;
        let (mut entries, mut index, mut kmap, mut blobs) = (Vec::new(), serde_json::Map::new(), serde_json::Map::new(), Vec::new());
        for en in &state.entries {
            let (Some(key), Some(path)) = (keys.get(&en.id), files::file_path(self, SUB, &en.id)) else { continue };
            index.insert(en.id.clone(), json!({ "s": en.size, "m": en.mime, "a": u8::from(en.animated), "n": en.name }));
            kmap.insert(en.id.clone(), Value::String(key.clone()));
            blobs.push((format!("emoji:{}", en.id), path));
            entries.push(en.clone());
        }
        Ok((json!({ "entries": entries, "tombstones": state.tombstones }), index, kmap, blobs))
    }

    /// Restore a backup's stickers: merge (restoring onto a device that has stickers never drops them); keep an image only if
    /// its sealed file opens with the backup's key AND hashes to its id.
    pub(crate) fn sticker_backup_restore(&self, library: &Value, keys: &Value, sealed: &BTreeMap<String, Vec<u8>>) -> Result<bool> {
        let remote = sanitize_state_cap(library.get("entries").unwrap_or(&Value::Null), library.get("tombstones").unwrap_or(&Value::Null), MAX_BYTES);
        let _edit = self.own_edit_guard();
        let (local, mut local_keys) = load(self)?;
        let (mut usable, mut written) = (Vec::new(), BTreeSet::new());
        for entry in &remote.entries {
            if local_keys.contains_key(&entry.id) && files::has_file(self, SUB, &entry.id) { usable.push(entry.clone()); continue; }
            let (Some(key), Some(bytes)) = (keys.get(&entry.id).and_then(Value::as_str), sealed.get(&entry.id)) else { continue };
            let Ok(plain) = files::open_sealed(bytes, key) else { continue };
            if !bytes_match_cap(entry, &plain, MAX_BYTES) { continue; }
            if files::write_sealed(self, SUB, &entry.id, bytes).is_ok() {
                local_keys.insert(entry.id.clone(), key.to_owned());
                written.insert(entry.id.clone());
                usable.push(entry.clone());
            }
        }
        let merged = prune_tombstones(&merge_libraries(&local, &EmojiState { entries: usable, tombstones: remote.tombstones.clone() }), cl_net::api::now_ms());
        let changed = shape(&merged) != shape(&local) || !written.is_empty();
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

/// Is `name` a valid sticker / emoji name (`^[a-z0-9_]{2,32}$`)?
pub fn is_sticker_name(n: &str) -> bool { is_emoji_name(n) }

#[cfg(test)]
mod tests {
    use super::*;

    const ID_A: &str = "p_0123456789abcdef0123456789abcdef";

    #[test]
    fn a_512_kib_entry_is_valid_for_stickers_and_not_for_emojis() {
        let v = json!({ "id": ID_A, "name": "wave", "mime": "image/png", "animated": false, "size": 400_000, "order": 0, "at": 1, "addedAt": 1 });
        assert!(super::super::emojis::entry_from_json(&v).is_none(), "the emoji library caps at 256 KiB");
        let st = sanitize_state_cap(&json!([v]), &json!({}), MAX_BYTES);
        assert_eq!(st.entries.len(), 1);
        let too_big = json!({ "id": ID_A, "name": "wave", "mime": "image/png", "animated": false, "size": 600_000, "order": 0, "at": 1, "addedAt": 1 });
        assert!(sanitize_state_cap(&json!([too_big]), &json!({}), MAX_BYTES).entries.is_empty());
    }

    #[test]
    fn payload_decode_keeps_only_well_formed_files() {
        let r = decode_payload(&json!({ "v": 1, "entries": [], "tombstones": {}, "files": { ID_A: "AAAA", "../x": "BBBB", "p_bad": "CCCC" } }).to_string()).unwrap();
        assert_eq!(r.files.keys().collect::<Vec<_>>(), vec![ID_A]);
        assert!(decode_payload("not json").is_err());
        assert!(decode_payload("[]").is_err());
    }
}
