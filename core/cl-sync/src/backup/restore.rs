//! Open and apply a backup — desktop `openBackupFile` / `applyBackupContainer`.
//!
//! Order matters and mirrors desktop: the passphrase is checked by opening the sealed index, the
//! ACCOUNT is checked against that index before any record is read, every record is verified
//! against the hash the index declares, and only then is anything written — in one transaction
//! (`history_vault::import_vault`), as a merge. A refused or damaged backup changes nothing.
use std::collections::BTreeMap;
use std::path::Path;

use cl_crypto::backup_container::ByteSource;
use cl_crypto::backup_v4::{is_container, open_any, Opened};
use cl_store::Store;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::io::FileSource;
use super::plan::merge_buckets;
use super::{BackupError, Result};
use crate::history_vault::{import_vault, ImportError, Refusal};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    V4,
    V3,
    /// The legacy single full-vault file (`"CL" 0x02`).
    V2,
    /// The oldest recovery blob (no magic, 100k SHA-256).
    V1,
}

pub struct OpenedBackup {
    pub format: Format,
    pub user_id: String,
    /// 0 for the legacy formats (they carry none).
    pub generation: u64,
    pub created_at: String,
    pub records: u32,
    inner: Inner,
}

enum Inner {
    Container(Box<Opened>, FileSource),
    Legacy(Zeroizing<Vec<u8>>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Restored {
    pub messages: u32,
    pub duplicates: u32,
    pub skipped: u32,
    pub conversations: Vec<String>,
    /// Record kinds a newer build wrote that this one does not know (skipped, as desktop does).
    pub unknown_records: u32,
    /// `gif:` / `emoji:` / `att:` / `sound:` records handed to the sink and kept.
    pub blobs_applied: u32,
    /// Settings written to this phone from the backup (set by the engine after the restore).
    pub settings_applied: u32,
    /// Blob records that were damaged, or that the sink declined (a missing key, a failed hash).
    pub blob_records_not_applied: u32,
    /// Desktop-shaped settings found in `meta` (JSON object).
    pub settings_json: String,
    /// The whole `meta` record: the caller applies GIF / emoji / settings parts from it.
    pub meta: serde_json::Map<String, Value>,
}

/// Receives blob records as they are restored (after the history is in).
pub trait BlobSink {
    /// `kind`: `gif` | `emoji` | `att` | `sound`. Return false to decline (not kept).
    fn blob(&mut self, kind: &str, key: &str, bytes: &[u8], meta: &serde_json::Map<String, Value>) -> bool;
}

/// A sink that keeps nothing (history-only restore, and tests).
pub struct NoBlobs;
impl BlobSink for NoBlobs {
    fn blob(&mut self, _: &str, _: &str, _: &[u8], _: &serde_json::Map<String, Value>) -> bool { false }
}

/// A record that fails to decrypt or to match its hash AFTER the index opened is damage (or a
/// spliced file), never "wrong passphrase" — the passphrase already opened the sealed index.
fn damaged(e: cl_crypto::backup_container::ContainerError) -> BackupError {
    match e {
        cl_crypto::backup_container::ContainerError::AuthFailed => BackupError::Damaged("a record failed its integrity check".into()),
        other => other.into(),
    }
}

fn io_err(e: std::io::Error) -> BackupError {
    BackupError::Io(e.to_string())
}

/// Open `path` with the passphrase. Errors: not a backup, wrong passphrase, damaged.
pub fn open_backup(path: &Path, password: &str) -> Result<OpenedBackup> {
    let file = std::fs::File::open(path).map_err(io_err)?;
    let source = FileSource(file);
    let size = source.size()?;
    let head = source.read(0, 3.min(size as usize))?;
    if is_container(&head) {
        let opened = open_any(&source, password, None)?;
        let format = if opened.version() == 4 { Format::V4 } else { Format::V3 };
        return Ok(OpenedBackup {
            format,
            user_id: opened.user_id().to_owned(),
            generation: opened.generation(),
            created_at: opened.created_at().to_owned(),
            records: opened.records().len() as u32,
            inner: Inner::Container(Box::new(opened), source),
        });
    }
    if size < 28 {
        return Err(BackupError::NotABackup);
    }
    let whole = source.read(0, size as usize)?;
    let format = if whole.starts_with(&[0x43, 0x4c, 0x02]) { Format::V2 } else { Format::V1 };
    let plain = cl_crypto::blob::decrypt_backup(password, &whole).map_err(|_| BackupError::WrongPassphrase)?;
    let vault: Value = serde_json::from_slice(&plain).map_err(|_| BackupError::NotABackup)?;
    // A chunked-manifest layout needs its sibling chunk files; a single picked file cannot restore it.
    if vault.get("chunks").is_some_and(Value::is_array) && vault.get("history").is_none() {
        return Err(BackupError::ChunkedManifest);
    }
    let user_id = vault.get("userId").and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok(OpenedBackup { format, user_id, generation: 0, created_at: String::new(), records: 1, inner: Inner::Legacy(plain) })
}

fn refusal(r: Refusal) -> BackupError {
    match r {
        Refusal::WrongAccount => BackupError::WrongAccount,
        Refusal::MissingAccount => BackupError::MissingAccount,
        other => BackupError::Damaged(other.message().to_owned()),
    }
}

/// Apply an opened backup to this device for account `me`.
pub fn apply_backup(store: &mut Store, backup: &OpenedBackup, me: &str, my_device: &str, now_ms: i64, sink: &mut dyn BlobSink) -> Result<Restored> {
    if backup.user_id.is_empty() {
        return Err(BackupError::MissingAccount);
    }
    if backup.user_id != me {
        return Err(BackupError::WrongAccount);
    }
    let mut restored = Restored::default();
    let mut pending_blobs: Vec<(String, String, String)> = Vec::new();
    let vault_bytes: Zeroizing<Vec<u8>> = match &backup.inner {
        Inner::Legacy(plain) => plain.clone(),
        Inner::Container(opened, source) => {
            let mut meta: Map<String, Value> = match serde_json::from_slice(&opened.read_bytes(source, "meta").map_err(damaged)?) {
                Ok(Value::Object(m)) => m,
                _ => return Err(BackupError::Damaged("the settings record is not readable".into())),
            };
            let mut dm: BTreeMap<String, BTreeMap<String, Vec<Value>>> = BTreeMap::new();
            let mut ch: BTreeMap<String, BTreeMap<String, Vec<Value>>> = BTreeMap::new();
            let mut blob_ids: Vec<(String, String, String)> = Vec::new();
            // Decode EVERYTHING (and verify every hash) before the first write.
            for r in opened.records() {
                if r.id == "meta" {
                    continue;
                }
                let (prefix, rest) = r.id.split_once(':').unwrap_or((r.id.as_str(), ""));
                match prefix {
                    "dm" | "ch" => {
                        let (key, bucket) = rest.rsplit_once(':').unwrap_or((rest, ""));
                        let rows: Vec<Value> = match serde_json::from_slice(&opened.read_bytes(source, &r.id).map_err(damaged)?) {
                            Ok(Value::Array(a)) => a,
                            _ => return Err(BackupError::Damaged(format!("record \"{}\" is not a message list", r.id))),
                        };
                        let target = if prefix == "dm" { &mut dm } else { &mut ch };
                        target.entry(key.to_owned()).or_default().insert(bucket.to_owned(), rows);
                    }
                    "gif" | "emoji" | "att" | "sound" => blob_ids.push((prefix.to_owned(), rest.to_owned(), r.id.clone())),
                    _ => restored.unknown_records += 1,
                }
            }
            let settings: Map<String, Value> = meta
                .iter()
                .filter(|(k, _)| !["version", "userId", "deviceId", "topics", "retentionSaves", "pinnedMessages", "localChannelPins", "retentionPolicy"].contains(&k.as_str()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            restored.settings_json = serde_json::to_string(&Value::Object(settings)).unwrap_or_default();
            restored.meta = meta.clone();
            pending_blobs = blob_ids;
            meta.insert("history".into(), Value::Object(merge_buckets(dm)));
            let channels = merge_buckets(ch);
            if !channels.is_empty() {
                meta.insert("channelHistory".into(), Value::Object(channels));
            }
            Zeroizing::new(serde_json::to_vec(&Value::Object(meta)).map_err(|e| BackupError::Other(e.to_string()))?)
        }
    };
    match import_vault(store, &vault_bytes, me, my_device, now_ms) {
        Ok(stats) => {
            if let Inner::Container(opened, source) = &backup.inner {
                // Sounds first (settings point at them), then everything else — desktop's order.
                pending_blobs.sort_by_key(|(k, _, _)| k != "sound");
                for (kind, key, id) in &pending_blobs {
                    match opened.read_bytes(source, id) {
                        Ok(bytes) if sink.blob(kind, key, &bytes, &restored.meta) => restored.blobs_applied += 1,
                        _ => restored.blob_records_not_applied += 1,
                    }
                }
            }
            restored.messages = stats.messages;
            restored.duplicates = stats.duplicates;
            restored.skipped = stats.skipped;
            restored.conversations = stats.conversations;
            Ok(restored)
        }
        Err(ImportError::Refused(r)) => Err(refusal(r)),
        Err(ImportError::Store(e)) => Err(BackupError::Other(e.to_string())),
    }
}
