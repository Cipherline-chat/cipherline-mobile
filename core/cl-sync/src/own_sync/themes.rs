//! `themes` (magic `CLTHM1`) — the custom theme library that follows the account between its own devices
//! (desktop `utils/customThemeSync.ts` + `services/customThemeSyncService.ts`). The merge rules and payload live in
//! `app_theme::library`; this file is storage, the slot glue, backups and the Engine API the apps call.
//!
//! What a device USES is device-local (setting `app_theme.active`, desktop's mirror JSON) and never syncs. The prod
//! API before the `themes` slot answers 400: "sync not available yet", silent, 30-minute stand-down (as card_styles).
use cl_store::repo;
use serde_json::{Map, Value};

use super::{Applied, Built, OwnSlot, SlotKind};
use crate::app_theme::library::{self as lib, ActiveTheme, EditKind, StoredTheme, ThemeState};
use crate::app_theme::{self, CustomThemeDef, Scheme};
use crate::engine::{Engine, EngineEvent};
use crate::Result;

pub const SLOT: &str = lib::SLOT;
pub const MAGIC: &str = lib::MAGIC;
const LIBRARY_META: &str = "app_theme.library";
const STAMPS_META: &str = "app_theme.meta";
/// The device's choice (desktop mirror JSON). Read with `Engine::setting`.
pub const ACTIVE_SETTING: &str = "app_theme.active";

fn now() -> f64 { cl_net::api::now_ms() as f64 }

pub(crate) fn load_library(c: &cl_store::rusqlite::Connection) -> Vec<StoredTheme> {
    lib::parse_library(repo::meta_get(c, LIBRARY_META).ok().flatten().as_deref())
}

fn load_meta(c: &cl_store::rusqlite::Connection, now: f64) -> lib::ThemeMeta {
    lib::parse_meta(repo::meta_get(c, STAMPS_META).ok().flatten().as_deref(), now)
}

fn load_state(c: &cl_store::rusqlite::Connection, now: f64) -> ThemeState {
    lib::build_local_state(&load_library(c), &load_meta(c, now))
}

fn persist(c: &cl_store::rusqlite::Connection, s: &ThemeState) -> cl_store::Result<()> {
    repo::meta_set(c, LIBRARY_META, &lib::serialize_library(&lib::library_from_state(s)))?;
    repo::meta_set(c, STAMPS_META, &lib::serialize_meta(&lib::meta_from_state(s)))
}

// ── backups and device transfers (desktop `kv`) ───────────────────────────────────────────

pub fn is_kv_key(k: &str) -> bool { k == lib::LIBRARY_KV_KEY || k == lib::META_KV_KEY || k == lib::ACTIVE_KV_KEY }

/// The library, its stamps and the applied-theme mirror as desktop `kv` entries. Nothing for what was never set.
pub fn export_kv(c: &cl_store::rusqlite::Connection) -> Map<String, Value> {
    let mut out = Map::new();
    if repo::meta_get(c, LIBRARY_META).ok().flatten().is_some() {
        out.insert(lib::LIBRARY_KV_KEY.into(), Value::String(lib::serialize_library(&load_library(c))));
        out.insert(lib::META_KV_KEY.into(), Value::String(lib::serialize_meta(&load_meta(c, now()))));
    }
    if let Some(a) = lib::parse_active(repo::meta_get(c, &format!("setting:{ACTIVE_SETTING}")).ok().flatten().as_deref()) {
        out.insert(lib::ACTIVE_KV_KEY.into(), Value::String(lib::serialize_active(&a)));
    }
    out
}

/// Desktop's restore rule: each carried key replaces this device's (re-validated). Returns (library carried,
/// active theme carried).
pub fn import_kv(c: &cl_store::rusqlite::Connection, kv: &Map<String, Value>, now_ms: i64) -> (bool, bool) {
    let mut lib_carried = false;
    if let Some(raw) = kv.get(lib::LIBRARY_KV_KEY).and_then(Value::as_str) {
        let items = lib::parse_library(Some(raw));
        if repo::meta_set(c, LIBRARY_META, &lib::serialize_library(&items)).is_ok() {
            lib_carried = true;
            if let Some(m) = kv.get(lib::META_KV_KEY).and_then(Value::as_str) {
                let _ = repo::meta_set(c, STAMPS_META, &lib::serialize_meta(&lib::parse_meta(Some(m), now_ms as f64)));
            }
        }
    }
    let mut active = false;
    if let Some(a) = kv.get(lib::ACTIVE_KV_KEY).and_then(Value::as_str).and_then(|r| lib::parse_active(Some(r))) {
        active = repo::meta_set(c, &format!("setting:{ACTIVE_SETTING}"), &lib::serialize_active(&a)).is_ok();
    }
    (lib_carried, active)
}

pub struct Themes;

impl SlotKind for Themes {
    const SLOT: &'static str = SLOT;
    const MAGIC: &'static str = MAGIC;
    type State = ThemeState;
    type Remote = ThemeState;

    fn local(e: &Engine) -> Result<ThemeState> {
        let n = now();
        Ok(e.with_read(|s| -> cl_store::Result<ThemeState> { Ok(load_state(s.conn(), n)) })?)
    }
    fn is_empty(s: &ThemeState) -> bool { s.items.is_empty() && s.tombstones.is_empty() }
    fn merge(a: &ThemeState, b: &ThemeState) -> ThemeState { lib::merge(a, b, now()) }
    fn same(a: &ThemeState, b: &ThemeState) -> bool { lib::same_state(a, b) }
    fn decode(text: &str) -> Result<ThemeState> {
        lib::parse_payload(text, now()).map_err(|e| crate::SyncError::State(format!("themes snapshot refused: {e}")))
    }
    fn apply(e: &Engine, remote: ThemeState) -> Result<Applied<ThemeState>> {
        let n = now();
        let changed = {
            let mut store = e.store.lock().unwrap();
            store.tx(|c| {
                let local = load_state(c, n);
                let merged = lib::merge(&local, &remote, n);
                if lib::same_state(&merged, &local) { return Ok(false); }
                persist(c, &merged)?;
                Ok(true)
            })?
        };
        Ok(Applied { changed, view_state: remote })
    }
    fn build(e: &Engine, now_ms: i64) -> Result<Option<Built<ThemeState>>> {
        let state = Self::local(e)?;
        Ok(Some(Built { payload_json: lib::build_payload(&state, now_ms as f64), state }))
    }
}

/// Why the library refused a write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryRefusal { Full, Invalid, Missing, Storage }

impl LibraryRefusal {
    pub fn text(self) -> &'static str {
        match self {
            LibraryRefusal::Full => "You have 24 themes. Delete one to add another.",
            LibraryRefusal::Invalid => "That theme cannot be used.",
            LibraryRefusal::Missing => "That theme is no longer in your themes.",
            LibraryRefusal::Storage => "Could not save this theme.",
        }
    }
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, &mut b);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

impl Engine {
    /// "Your themes", in display order, every item re-validated.
    pub fn theme_library(&self) -> Vec<StoredTheme> {
        self.with_read(|s| -> cl_store::Result<Vec<StoredTheme>> { Ok(load_library(s.conn())) }).unwrap_or_default()
    }

    /// Library first, then its stamps (desktop `writeLibrary`); then publish + tell the UI.
    fn theme_write(&self, items: Vec<StoredTheme>, kind: EditKind, id: &str) -> std::result::Result<(), LibraryRefusal> {
        let n = now();
        let ok = self.with_store(|s| -> cl_store::Result<()> {
            let c = s.conn();
            let before = load_library(c);
            let meta0 = load_meta(c, n);
            let meta1 = lib::meta_from_state(&lib::build_local_state(&before, &meta0));
            repo::meta_set(c, LIBRARY_META, &lib::serialize_library(&items))?;
            repo::meta_set(c, STAMPS_META, &lib::serialize_meta(&lib::stamp_edit(&meta1, kind, id, n)))
        }).is_ok();
        if !ok { return Err(LibraryRefusal::Storage); }
        self.emit(EngineEvent::OwnDataChanged(SLOT.into()));
        self.own_sync_changed(OwnSlot::Themes);
        Ok(())
    }

    /// USER action: add a theme (re-validated, unique name).
    pub fn theme_create(&self, def: &CustomThemeDef) -> std::result::Result<StoredTheme, LibraryRefusal> {
        let n = app_theme::normalize(&def.to_value()).map_err(|_| LibraryRefusal::Invalid)?;
        let cur = self.theme_library();
        if cur.len() >= lib::LIBRARY_MAX { return Err(LibraryRefusal::Full); }
        let taken: Vec<String> = cur.iter().map(|t| t.def.name.clone()).collect();
        let mut d = n.def;
        d.name = app_theme::unique_name(&d.name, &taken);
        let entry = StoredTheme { id: new_id(), def: d };
        let mut items = cur;
        items.push(entry.clone());
        self.theme_write(items, EditKind::Create, &entry.id)?;
        Ok(entry)
    }

    /// USER action: replace a theme's name / colours (same id).
    pub fn theme_update(&self, id: &str, def: &CustomThemeDef) -> std::result::Result<StoredTheme, LibraryRefusal> {
        let n = app_theme::normalize(&def.to_value()).map_err(|_| LibraryRefusal::Invalid)?;
        let cur = self.theme_library();
        if !cur.iter().any(|t| t.id == id) { return Err(LibraryRefusal::Missing); }
        let entry = StoredTheme { id: id.to_owned(), def: n.def };
        let items = cur.into_iter().map(|t| if t.id == id { entry.clone() } else { t }).collect();
        self.theme_write(items, EditKind::Edit, id)?;
        // The device's own snapshot follows an edit of the theme in use.
        if let Some(ActiveTheme::Custom { id: aid, .. }) = self.active_theme_choice() {
            if aid == id { self.theme_store_active(&ActiveTheme::Custom { id: aid, snapshot: Some(entry.def.clone()) }); }
        }
        Ok(entry)
    }

    /// USER action: "<name> copy".
    pub fn theme_duplicate(&self, id: &str) -> std::result::Result<StoredTheme, LibraryRefusal> {
        let src = self.theme_library().into_iter().find(|t| t.id == id).ok_or(LibraryRefusal::Missing)?;
        let mut d = src.def;
        d.name = format!("{} copy", app_theme::js_slice(&d.name, 33));
        self.theme_create(&d)
    }

    /// USER action: delete. The theme in use falls back to its base built-in (desktop onMissing 'builtin').
    pub fn theme_remove(&self, id: &str) -> std::result::Result<(), LibraryRefusal> {
        let cur = self.theme_library();
        let Some(gone) = cur.iter().find(|t| t.id == id).cloned() else { return Err(LibraryRefusal::Missing) };
        self.theme_write(cur.into_iter().filter(|t| t.id != id).collect(), EditKind::Remove, id)?;
        if let Some(ActiveTheme::Custom { id: aid, snapshot }) = self.active_theme_choice() {
            if aid == id {
                let base = snapshot.map(|d| d.base).unwrap_or(gone.def.base);
                self.theme_store_active(&ActiveTheme::Builtin(base.as_str().into()));
            }
        }
        Ok(())
    }

    /// The device's choice (None = never chose: Dark).
    pub fn active_theme_choice(&self) -> Option<ActiveTheme> {
        lib::parse_active(self.setting(ACTIVE_SETTING).as_deref())
    }

    fn theme_store_active(&self, a: &ActiveTheme) {
        let _ = self.set_setting(ACTIVE_SETTING, Some(&lib::serialize_active(a)));
        self.emit(EngineEvent::OwnDataChanged(SLOT.into()));
    }

    /// USER action: use a built-in preference (incl. `system`) on this device.
    pub fn theme_choose_builtin(&self, pref: &str) -> bool {
        if !app_theme::is_theme_preference(pref) { return false; }
        self.theme_store_active(&ActiveTheme::Builtin(pref.into()));
        true
    }

    /// USER action: use a library theme on this device (its normalised snapshot is kept with the choice).
    pub fn theme_choose_custom(&self, id: &str) -> bool {
        let Some(t) = self.theme_library().into_iter().find(|t| t.id == id) else { return false };
        self.theme_store_active(&ActiveTheme::Custom { id: t.id, snapshot: Some(t.def) });
        true
    }

    /// What this device shows: the custom theme (library entry with the chosen id — a synced edit re-applies — else
    /// the device's own snapshot, kept even when the library lost it), or the built-in preference.
    pub fn active_theme_resolved(&self) -> ResolvedChoice {
        match self.active_theme_choice() {
            None => ResolvedChoice::Builtin("dark".into()),
            Some(ActiveTheme::Builtin(p)) => ResolvedChoice::Builtin(p),
            Some(ActiveTheme::Custom { id, snapshot }) => {
                let lib_def = self.theme_library().into_iter().find(|t| t.id == id).map(|t| t.def);
                match lib_def.or(snapshot) {
                    Some(def) => ResolvedChoice::Custom { id, def },
                    None => ResolvedChoice::Builtin("dark".into()),
                }
            }
        }
    }

    /// A backup restore / device transfer brought themes: restamp so the restored library wins, then publish.
    pub(crate) fn themes_restored(&self) {
        let n = now();
        let restamped = self.with_store(|s| -> cl_store::Result<bool> {
            let st = load_state(s.conn(), n);
            if st.items.is_empty() { return Ok(false); }
            persist(s.conn(), &lib::restamp_all(&st, n))?;
            Ok(true)
        }).unwrap_or(false);
        self.emit(EngineEvent::OwnDataChanged(SLOT.into()));
        if restamped { self.own_sync_changed(OwnSlot::Themes); }
    }
}

/// What the device shows, resolved (no OS state: `system` is resolved by the app).
#[derive(Clone, Debug, PartialEq)]
pub enum ResolvedChoice { Builtin(String), Custom { id: String, def: CustomThemeDef } }

impl ResolvedChoice {
    pub fn base_scheme(&self) -> Option<Scheme> { match self { ResolvedChoice::Custom { def, .. } => Some(def.base), _ => None } }
}

