//! FFI for encrypted backups (docs/handoff/backups.md). A separate file so it merges cleanly.
//!
//! The platform copies the `.enc` between the user's chosen destination (Android SAF / iOS Files)
//! and a LOCAL staging file; the core only ever sees the local path.
use std::path::PathBuf;

use cl_sync::backup::{floor, restore::Format, run::RunOutcome, BackupError};

use super::{join, ClEngine, ClError};

fn err(e: BackupError) -> ClError {
    // `kind` is carried in the message prefix so the UI can branch without parsing prose:
    // wrong_passphrase | wrong_account | missing_account | not_a_backup | chunked | damaged | io | other
    ClError::Failed { message: e.to_string() }
}

/// Machine-readable reason for a backup error message (the same wording `err` produced).
#[uniffi::export]
pub fn backup_error_kind(message: String) -> String {
    let m = message.as_str();
    if m.starts_with("Could not decrypt") { "wrong_passphrase" }
    else if m.starts_with("This folder already holds") { "folder_holds_other" }
    else if m.contains("different account") { "wrong_account" }
    else if m.contains("missing account") { "missing_account" }
    else if m.contains("isn’t a Cipherline backup") { "not_a_backup" }
    else if m.contains("separate chunk files") { "chunked" }
    else if m.starts_with("This backup file is damaged") { "damaged" }
    else if m.starts_with("Could not read or write") { "io" }
    else { "other" }
    .to_owned()
}

#[derive(uniffi::Record)]
pub struct BackupRunFfi {
    /// The vault was unchanged since the last backup: nothing was written.
    pub skipped: bool,
    pub generation: u64,
    pub bytes: u64,
    pub dead_bytes: u64,
    pub records: u32,
    pub updated: u32,
    pub carried: u32,
    pub compacted: bool,
    /// ISO time sealed inside the file (also the floor mark).
    pub created_at: String,
}

impl From<RunOutcome> for BackupRunFfi {
    fn from(o: RunOutcome) -> Self {
        Self { skipped: o.skipped, generation: o.generation, bytes: o.bytes, dead_bytes: o.dead_bytes, records: o.records, updated: o.updated, carried: o.carried, compacted: o.compacted, created_at: o.created_at }
    }
}

#[derive(uniffi::Record)]
pub struct BackupInfoFfi {
    /// `v4` | `v3` | `v2` | `v1`
    pub format: String,
    pub generation: u64,
    pub created_at: String,
    pub records: u32,
    /// The backup was made by the signed-in account.
    pub same_account: bool,
}

#[derive(uniffi::Record)]
pub struct BackupRestoredFfi {
    pub messages: u32,
    pub duplicates: u32,
    pub skipped: u32,
    pub conversations: u32,
    pub unknown_records: u32,
    /// GIF / emoji / attachment / sound records in the file that this build does not apply yet.
    pub blob_records_not_applied: u32,
    /// GIF / emoji / attachment / sound records restored.
    pub blobs_applied: u32,
    /// Settings written to this phone.
    pub settings_applied: u32,
    /// Desktop-shaped settings found in the backup (JSON object).
    pub settings_json: String,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// New phone, no history yet, offer not dismissed: show "Restore from a backup?".
    pub fn backup_offer_needed(&self) -> bool {
        self.engine.backup_offer_needed()
    }

    pub fn dismiss_backup_offer(&self) {
        self.engine.dismiss_backup_offer()
    }

    /// Back this account up into the local file `path` (create / update in place / skip when
    /// unchanged). `max_attachment_bytes` 0 = no limit (desktop default 25 MiB).
    pub async fn backup_run(&self, path: String, passphrase: String, include_attachments: bool, max_attachment_bytes: u64) -> Result<BackupRunFfi, ClError> {
        let e = self.engine.clone();
        let out = self.rt.spawn(async move { e.backup_run(PathBuf::from(path), passphrase, include_attachments, max_attachment_bytes).await }).await.map_err(join)?;
        out.map(Into::into).map_err(err)
    }

    /// Open a backup file without applying it: passphrase check + what it holds.
    pub async fn backup_open(&self, path: String, passphrase: String) -> Result<BackupInfoFfi, ClError> {
        let e = self.engine.clone();
        let i = self.rt.spawn(async move { e.backup_open(PathBuf::from(path), passphrase).await }).await.map_err(join)?.map_err(err)?;
        Ok(BackupInfoFfi {
            format: match i.format { Format::V4 => "v4", Format::V3 => "v3", Format::V2 => "v2", Format::V1 => "v1" }.into(),
            generation: i.generation,
            created_at: i.created_at,
            records: i.records,
            same_account: i.same_account,
        })
    }

    /// Restore a backup file into this device (a merge). Refuses another account's backup.
    pub async fn backup_restore(&self, path: String, passphrase: String) -> Result<BackupRestoredFfi, ClError> {
        let e = self.engine.clone();
        let r = self.rt.spawn(async move { e.backup_restore(PathBuf::from(path), passphrase).await }).await.map_err(join)?.map_err(err)?;
        Ok(BackupRestoredFfi {
            messages: r.messages,
            duplicates: r.duplicates,
            skipped: r.skipped,
            conversations: r.conversations.len() as u32,
            unknown_records: r.unknown_records,
            blob_records_not_applied: r.blob_records_not_applied,
            blobs_applied: r.blobs_applied,
            settings_applied: r.settings_applied,
            settings_json: r.settings_json,
        })
    }
}

/// Rollback guard: does a backup whose sealed index says `(generation, created_at)` look older
/// than the mark this device last wrote at that destination? `older_timestamp` |
/// `older_generation` | "" (no opinion).
#[uniffi::export]
pub fn backup_stale_reason(floor_generation: Option<u64>, floor_created_at: Option<String>, generation: u64, created_at: String) -> String {
    let f = match (floor_generation, floor_created_at) {
        (Some(g), Some(t)) => Some(floor::Mark { generation: g, created_at: t }),
        _ => None,
    };
    match floor::compare(f.as_ref(), &floor::Mark { generation, created_at }) {
        Some(floor::StaleReason::OlderTimestamp) => "older_timestamp",
        Some(floor::StaleReason::OlderGeneration) => "older_generation",
        None => "",
    }
    .to_owned()
}

/// Desktop's backup passphrase strength rule. "" = acceptable, otherwise the sentence to show.
#[uniffi::export]
pub fn backup_passphrase_problem(passphrase: String, saved: Option<String>, account_words: Vec<String>) -> String {
    let words: Vec<&str> = account_words.iter().map(String::as_str).collect();
    cl_sync::backup::judge_passphrase(&passphrase, saved.as_deref(), &words).err().unwrap_or_default()
}
