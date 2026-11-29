//! The `Engine` side of backups: take the account's history, settings, GIFs, emojis, attachments and
//! sounds out of the app, or put a restored backup back. The passphrase only lives in the caller's
//! stack frame and `Zeroizing`.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use cl_store::repo;
use serde_json::{json, Map, Value};

use super::plan::plan_from_vault;
use super::restore::{apply_backup, open_backup, BlobSink, Format, Restored};
use super::run::{run_backup, RunOutcome};
use super::settings_map::{self, Native, Write};
use super::BackupError;
use crate::engine::{Engine, EngineEvent};
use crate::history_vault::{export_vault, ExportError};

/// What `open_backup` tells the UI before it asks to apply anything.
#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub format: Format,
    pub generation: u64,
    pub created_at: String,
    pub records: u32,
    pub user_id: String,
    /// True when the backup was made by this account (the only kind a restore accepts).
    pub same_account: bool,
}

/// Desktop's defaults: attachments included, 25 MiB each (0 = no limit).
pub const DEFAULT_MAX_ATTACHMENT_BYTES: u64 = 25 * 1024 * 1024;

const OFFER_DISMISSED: &str = "backup_offer_dismissed";
const PASS_PREFIX: &str = "backup:pass:";
const SOUNDS_DIR: &str = "backup_sounds";

fn now_ms() -> i64 {
    cl_net::api::now_ms()
}

/// A custom-sound file name that is safe to put on disk (desktop `soundBasename` + a charset).
fn safe_sound_name(n: &str) -> Option<String> {
    let base = n.rsplit(['/', '\\']).next().unwrap_or("");
    let ok = !base.is_empty() && base.len() <= 120 && !base.starts_with('.') && base.chars().all(|c| c.is_ascii_alphanumeric() || " ._-()".contains(c));
    ok.then(|| base.to_owned())
}

struct EngineNative<'a>(&'a Engine);
impl Native for EngineNative<'_> {
    fn setting(&self, key: &str) -> Option<String> {
        self.0.setting(key)
    }
    fn pref(&self, key: &str) -> bool {
        self.0.pref(key)
    }
    fn passthrough(&self, kv_key: &str) -> Option<Value> {
        self.0.meta(&format!("{PASS_PREFIX}{kv_key}")).ok().flatten().and_then(|j| serde_json::from_str(&j).ok())
    }
}

/// Collects blob records during a restore. GIFs and emojis are kept in memory (small, and merged
/// afterwards through the same code a synced snapshot uses); attachments and sounds go straight to disk.
pub(crate) struct Sink {
    pub(crate) media_dir: Option<PathBuf>,
    pub(crate) gifs: BTreeMap<String, Vec<u8>>,
    pub(crate) emojis: BTreeMap<String, Vec<u8>>,
    pub(crate) att_written: Vec<String>,
}

impl Sink {
    pub(crate) fn new(media_dir: Option<PathBuf>) -> Self { Sink { media_dir, gifs: BTreeMap::new(), emojis: BTreeMap::new(), att_written: vec![] } }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> bool {
    let Some(dir) = path.parent() else { return false };
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

impl BlobSink for Sink {
    fn blob(&mut self, kind: &str, key: &str, bytes: &[u8], _meta: &Map<String, Value>) -> bool {
        match kind {
            "gif" => {
                self.gifs.insert(key.to_owned(), bytes.to_vec());
                true
            }
            "emoji" => {
                self.emojis.insert(key.to_owned(), bytes.to_vec());
                true
            }
            "att" => {
                let safe: String = key.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                let Some(dir) = &self.media_dir else { return false };
                if safe.is_empty() || bytes.is_empty() {
                    return false;
                }
                // Never replace a ciphertext this device already holds.
                let path = dir.join(format!("{safe}.enc"));
                if path.is_file() || write_atomic(&path, bytes) {
                    self.att_written.push(safe);
                    true
                } else {
                    false
                }
            }
            "sound" => {
                let (Some(dir), Some(name)) = (&self.media_dir, safe_sound_name(key)) else { return false };
                write_atomic(&dir.join(SOUNDS_DIR).join(name), bytes)
            }
            _ => false,
        }
    }
}

impl Engine {
    /// First sign-in on a phone with NO history: offer "Restore from a backup" (independent of the
    /// other-device history sync — the usual reason to restore is that the old phone is gone).
    pub fn backup_offer_needed(&self) -> bool {
        !self.has_local_history() && self.meta(OFFER_DISMISSED).ok().flatten().is_none()
    }

    pub fn dismiss_backup_offer(&self) {
        let _ = self.with_store(|s| repo::meta_set(s.conn(), OFFER_DISMISSED, "1"));
    }

    fn account(&self) -> Result<(String, String), BackupError> {
        match (self.user_id(), self.device_id()) {
            (Some(u), Some(d)) => Ok((u, d)),
            _ => Err(BackupError::Other("Sign in first.".into())),
        }
    }

    /// Everything beyond the history that a backup carries, in desktop's shapes: `kv` blobs and
    /// `voiceSettings` (settings_map), the GIF library, My Emojis, the entrance sound — plus the
    /// blob files to write as `gif:` / `emoji:` / `sound:` records.
    pub(crate) fn backup_extras(&self) -> (Map<String, Value>, Vec<(String, PathBuf)>) {
        let mut extra = Map::new();
        let mut blobs: Vec<(String, PathBuf)> = Vec::new();
        let (kv, voice) = settings_map::export(&EngineNative(self));
        let mut kv = kv;
        for (k, v) in self.ach_backup_kv() {
            kv.insert(k, v);
        }
        // Timed mutes: desktop's `cipherline_mutes_{uid}` record (`{"v":1,"mutes":{id:{"until":ms|null}}}`), lapsed entries dropped.
        if let Some(blob) = self.mutes_backup_blob() {
            kv.insert(crate::timed_mute::MUTES_KEY.into(), Value::String(blob));
        }
        // The server rail (order + folders) — desktop includes both keys in its backup.
        if let Ok(Some(rail)) = self.with_read(|s| crate::history_vault::rail_kv(s.conn())) {
            kv.extend(rail);
        }
        // Collapsed categories and sub-categories (desktop: included, one map per server).
        kv.extend(self.with_read(|s| crate::collapse_kv::export(s.conn())));
        // Message styles: "My styles" + its sync meta + the reader's mode (desktop backupRegistry includes all three).
        kv.extend(self.with_read(|s| -> cl_store::Result<Map<String, Value>> { Ok(crate::own_sync::card_styles::export_kv(s.conn())) }).unwrap_or_default());
        // App themes: the custom library, its stamps and the applied-theme mirror (desktop backupRegistry includes all three).
        kv.extend(self.with_read(|s| -> cl_store::Result<Map<String, Value>> { Ok(crate::own_sync::themes::export_kv(s.conn())) }).unwrap_or_default());
        extra.insert("kv".into(), Value::Object(kv));
        extra.insert("voiceSettings".into(), voice);
        if let Ok((entries, ledger, keys, files)) = self.gif_backup_export() {
            extra.insert("gifFavorites".into(), entries);
            extra.insert("gifLedger".into(), ledger);
            extra.insert("gifKeys".into(), keys);
            blobs.extend(files);
        }
        if let Ok((library, index, keys, files)) = self.emoji_backup_export() {
            extra.insert("emojiLibrary".into(), library);
            extra.insert("emojiIndex".into(), index);
            extra.insert("emojiKeys".into(), keys);
            blobs.extend(files);
        }
        // My stickers (desktop `vault.stickerLibrary`): the library part, and the images join the SAME `emoji:<id>` records / index / keys.
        if let Ok((library, index, keys, files)) = self.sticker_backup_export() {
            extra.insert("stickerLibrary".into(), library);
            for (field, add) in [("emojiIndex", index), ("emojiKeys", keys)] {
                if let Value::Object(m) = extra.entry(field.to_owned()).or_insert_with(|| Value::Object(Default::default())) {
                    for (k, v) in add { m.entry(k).or_insert(v); }
                }
            }
            for f in files { if !blobs.iter().any(|(id, _)| *id == f.0) { blobs.push(f); } }
        }
        if let Some(sound) = self.entrance_sound_export() {
            extra.insert("entranceSound".into(), sound);
        }
        // Desktop custom notification sounds restored earlier travel on (no native UI plays them yet).
        if let Some(dir) = self.cfg.media_dir.as_ref().map(|d| d.join(SOUNDS_DIR)) {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for f in rd.flatten() {
                    if let Some(name) = f.file_name().to_str().and_then(safe_sound_name) {
                        blobs.push((format!("sound:{name}"), f.path()));
                    }
                }
            }
        }
        blobs.sort_by(|a, b| a.0.cmp(&b.0));
        (extra, blobs)
    }

    /// Build the plan from this device's data and write/update the `.enc` at `path`.
    /// `include_attachments` / `max_attachment_bytes` (0 = no limit): desktop `BackupCfg`.
    pub async fn backup_run(&self, path: PathBuf, password: String, include_attachments: bool, max_attachment_bytes: u64) -> Result<RunOutcome, BackupError> {
        let (me, device) = self.account()?;
        let e = self.arc();
        tokio::task::spawn_blocking(move || {
            let password = zeroize::Zeroizing::new(password);
            let exported = {
                let s = e.store.lock().unwrap();
                export_vault(s.conn(), &me, &device, None, now_ms()).map_err(|er| match er {
                    ExportError::TooLarge => BackupError::Other("There is too much history to back up in one file yet.".into()),
                    ExportError::Store(se) => BackupError::Other(se.to_string()),
                })?
            };
            let (extra, mut blobs) = e.backup_extras();
            let mut plan = plan_from_vault(&exported.plaintext, &me, Some(&Value::Object(extra).to_string()))?;
            drop(exported);
            if include_attachments {
                for (id, size) in &plan.attachments {
                    if max_attachment_bytes > 0 && *size > max_attachment_bytes as i64 {
                        continue;
                    }
                    let Some(p) = e.media_path(id).filter(|p| p.is_file()) else { continue };
                    if max_attachment_bytes > 0 && p.metadata().map(|m| m.len()).unwrap_or(0) > max_attachment_bytes {
                        continue;
                    }
                    blobs.push((format!("att:{id}"), p));
                }
            }
            plan.add_blobs(blobs);
            run_backup(&path, &password, &plan, &cl_crypto::time::to_iso(now_ms()))
        })
        .await
        .map_err(|_| BackupError::Other("the backup task stopped".into()))?
    }

    /// Open a backup file (passphrase + format) without applying it.
    pub async fn backup_open(&self, path: PathBuf, password: String) -> Result<BackupInfo, BackupError> {
        let me = self.user_id().unwrap_or_default();
        tokio::task::spawn_blocking(move || {
            let password = zeroize::Zeroizing::new(password);
            let o = open_backup(&path, &password)?;
            Ok(BackupInfo {
                format: o.format,
                generation: o.generation,
                created_at: o.created_at.clone(),
                records: o.records,
                same_account: !o.user_id.is_empty() && o.user_id == me,
                user_id: o.user_id,
            })
        })
        .await
        .map_err(|_| BackupError::Other("the backup task stopped".into()))?
    }

    /// Open `path`, check it belongs to this account, and merge it into this device: history, then
    /// GIFs / emojis / attachments / sounds, then settings.
    pub async fn backup_restore(&self, path: PathBuf, password: String) -> Result<Restored, BackupError> {
        let (me, device) = self.account()?;
        let e = self.arc();
        let media_dir = self.cfg.media_dir.clone();
        let (restored, sink) = tokio::task::spawn_blocking(move || {
            let password = zeroize::Zeroizing::new(password);
            let o = open_backup(&path, &password)?;
            let mut sink = Sink { media_dir, gifs: BTreeMap::new(), emojis: BTreeMap::new(), att_written: vec![] };
            let mut s = e.store.lock().unwrap();
            let r = apply_backup(&mut s, &o, &me, &device, now_ms(), &mut sink)?;
            Ok::<_, BackupError>((r, sink))
        })
        .await
        .map_err(|_| BackupError::Other("the restore task stopped".into()))??;
        self.restore_finish(restored, sink).await
    }

    /// Everything after the history merge: attachments become cached, GIFs / emojis / sound / settings land, the UI is told. Shared by
    /// a backup restore and a received transfer (`near::xfer`), so both apply exactly the same way.
    pub(crate) async fn restore_finish(&self, mut restored: Restored, sink: Sink) -> Result<Restored, BackupError> {
        // Attachments restored from the file are now cached: let the feed show them.
        if !sink.att_written.is_empty() {
            let _ = self.with_store(|s| {
                for id in &sink.att_written {
                    if let Ok(Some(m)) = repo::media(s.conn(), id) {
                        if m.state != "cached" {
                            let _ = repo::set_media_state(s.conn(), id, "cached", None);
                        }
                    }
                }
            });
        }
        let meta = restored.meta.clone();
        let null = Value::Null;
        let g = |k: &str| meta.get(k).unwrap_or(&null).clone();
        if !sink.gifs.is_empty() || meta.contains_key("gifFavorites") {
            let _ = self.gif_backup_restore(&g("gifFavorites"), &g("gifLedger"), &g("gifKeys"), &sink.gifs);
        }
        if meta.contains_key("emojiLibrary") {
            let _ = self.emoji_backup_restore(&g("emojiLibrary"), &g("emojiKeys"), &sink.emojis);
        }
        if meta.contains_key("stickerLibrary") {
            let _ = self.sticker_backup_restore(&g("stickerLibrary"), &g("emojiKeys"), &sink.emojis);
        }
        if let Some(sound) = meta.get("entranceSound") {
            self.entrance_sound_import(sound);
        }
        // Settings: mapped fields land on the phone's own settings; the original desktop blobs are
        // kept so the next backup still carries what the phone has no setting for.
        if let Some(Value::Object(kv)) = meta.get("kv") {
            // The rail came back with the history (import_vault applied it): a restore the person
            // asked for wins on every device, like desktop's (re-stamp + publish).
            if self.user_id().is_some_and(|me| crate::rail::from_kv(kv, &me).is_some()) {
                self.rail_stamp_local_change();
            }
            self.ach_backup_restore(kv);
            // Mutes come back MERGED into this device's (later end wins; see `timed_mute::merge`).
            if let Some(raw) = kv.get(crate::timed_mute::MUTES_KEY).and_then(Value::as_str) {
                let _ = self.merge_mutes_blob(raw);
            }
            // The library came back with the history (import_vault applied it): the restore wins (re-stamp + publish).
            if kv.contains_key(crate::card_style::LIBRARY_KV_KEY) {
                self.card_library_restored();
            }
            // App themes came back with the history (import_vault applied them): restamp + publish, and the
            // carried mirror re-applies the backup's theme on THIS device.
            if kv.keys().any(|k| crate::own_sync::themes::is_kv_key(k)) {
                self.themes_restored();
            }
            let writes = settings_map::import(kv, meta.get("voiceSettings"));
            restored.settings_applied = writes.iter().filter(|w| !matches!(w, Write::Passthrough(..))).count() as u32;
            for w in writes {
                match w {
                    Write::Setting(k, v) => {
                        let _ = self.set_setting(&k, Some(&v));
                    }
                    Write::Pref(k, on) => {
                        let _ = self.set_pref(&k, on).await;
                    }
                    Write::Passthrough(k, v) => {
                        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("{PASS_PREFIX}{k}"), &v.to_string()));
                    }
                }
            }
        } else if let Some(v) = meta.get("voiceSettings") {
            for w in settings_map::import(&Map::new(), Some(v)) {
                if let Write::Setting(k, val) = w {
                    let _ = self.set_setting(&k, Some(&val));
                    restored.settings_applied += 1;
                }
            }
        }
        if !restored.conversations.is_empty() {
            self.emit(EngineEvent::MessagesChanged(restored.conversations.clone()));
        }
        self.emit(EngineEvent::ConversationsChanged);
        // A restored rail layout (the vault's `kv`) redraws the rail.
        self.emit(EngineEvent::ServersChanged);
        let _ = json!(null);
        Ok(restored)
    }
}

/// Convenience for the FFI: does this path hold anything?
pub fn file_len(p: &Path) -> u64 {
    p.metadata().map(|m| m.len()).unwrap_or(0)
}
