//! Encrypted backups — desktop `services/driveBackup.ts` + `backupRecords.ts` on the phone.
//!
//! ONE `.enc` file per destination (the v4 container, `cl_crypto::backup_v4`), written here in a
//! LOCAL file the platform layer then copies to / from the user's chosen folder (Android SAF /
//! iOS Files), so the core never needs a seekable provider handle.
//!
//! - [`plan`]: the account's history (the same vault `history_vault::export_vault` builds for a
//!   device transfer) split into desktop's records: `meta`, `dm:<conv>:<YYYY-MM>`,
//!   `ch:<channel>:<YYYY-MM>`, plus the content fingerprint that lets an unchanged vault skip a run.
//! - [`run`]: skip-if-unchanged, in-place update (carry unchanged records, append changed ones,
//!   flip the sealed commit) and compaction once dead space passes 30 %.
//! - [`restore`]: open (v4, v3, and the legacy v2/v1 single-file vaults) → account-bound check →
//!   reassemble the vault → `history_vault::import_vault` (a merge, never a replace).
//! - [`floor`]: the out-of-file rollback guard (generation floor).
//!
//! Never in a backup (desktop `backupRegistry.ts`, BK-17): the identity key, prekeys, channel
//! keys, tokens, the backup passphrase itself. The vault carries none of them by construction.
pub mod engine_ext;
pub mod floor;
pub mod io;
pub mod plan;
pub mod restore;
pub mod run;
pub mod settings_map;

/// Why a backup operation failed. `Display` is the user-facing sentence (desktop wording).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
    #[error("Could not decrypt this backup with the given passphrase.")]
    WrongPassphrase,
    #[error("This backup belongs to a different account — refusing to restore.")]
    WrongAccount,
    #[error("This backup is missing account information — refusing to restore.")]
    MissingAccount,
    #[error("This isn’t a Cipherline backup file.")]
    NotABackup,
    /// Backing UP into a folder whose file was written under another passphrase or account.
    /// (Restore keeps the two wordings above; "could not decrypt" / "refusing to restore" are
    /// both misleading when the user pressed Back up.)
    #[error("This folder already holds a backup made with a different passphrase or by another account, so nothing was written. Pick another folder, or use the passphrase that backup was made with.")]
    FolderHoldsOtherBackup,
    #[error("This backup references separate chunk files — restore it from the folder that holds them on a computer.")]
    ChunkedManifest,
    #[error("This backup file is damaged: {0}")]
    Damaged(String),
    #[error("Could not read or write the backup file: {0}")]
    Io(String),
    #[error("{0}")]
    Other(String),
}

impl From<cl_crypto::backup_container::ContainerError> for BackupError {
    fn from(e: cl_crypto::backup_container::ContainerError) -> Self {
        use cl_crypto::backup_container::ContainerError as C;
        match e {
            C::AuthFailed => BackupError::WrongPassphrase,
            C::Format(m) => BackupError::Damaged(m),
            C::InvalidInput(m) => BackupError::Damaged(m),
            C::Io(m) => BackupError::Io(m),
            // a device-to-device transfer container is never a backup file
            C::TransferContainer => BackupError::NotABackup,
        }
    }
}

pub type Result<T> = std::result::Result<T, BackupError>;

#[cfg(test)]
mod tests;

/// Desktop `judgeBackupPassphrase` (zxcvbn score ≥ 3, the registration bar). `saved` is the
/// passphrase already on this device: the same string is always accepted (it keeps working);
/// restore never checks strength. `Err` carries the user-facing sentence.
pub fn judge_passphrase(passphrase: &str, saved: Option<&str>, user_inputs: &[&str]) -> std::result::Result<(), String> {
    if passphrase.is_empty() {
        return Err("Enter a backup passphrase first.".into());
    }
    if saved == Some(passphrase) {
        return Ok(());
    }
    let mut inputs: Vec<&str> = user_inputs.iter().copied().filter(|s| !s.is_empty()).collect();
    inputs.extend(["cipherline", "backup"]);
    let r = zxcvbn::zxcvbn(passphrase, &inputs);
    if u8::from(r.score()) >= 3 {
        return Ok(());
    }
    let hint = r
        .feedback()
        .and_then(|f| f.warning().map(|w| w.to_string()).or_else(|| f.suggestions().first().map(|s| s.to_string())))
        .unwrap_or_default();
    Err(format!(
        "Choose a stronger passphrase — anyone who gets the backup file can try guesses offline. A few unrelated words works well.{}",
        if hint.is_empty() { String::new() } else { format!(" ({hint})") }
    ))
}
