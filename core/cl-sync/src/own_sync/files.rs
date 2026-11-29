//! Sealed files on disk for the two stores that hold image bytes (saved GIF files, My Emojis).
//!
//! Same split as `avatars.rs`: the CIPHERTEXT lives under the engine's `media_dir`
//! (`<media_dir>/own/gifs/<id>.enc`, `<media_dir>/own/emojis/<id>.enc`), the per-file AES-256-GCM
//! key lives in the SQLCipher database, and bytes are decrypted in memory when needed. A file is
//! `IV(12) ‖ ciphertext ‖ tag(16)` — the layout desktop writes for a saved GIF (`encryptBlob` with
//! `bundleIv`), so a GIF's sealed bytes travel between devices unchanged.
use std::path::PathBuf;

use cl_crypto::blob;
use cl_crypto::encoding::b64;

use super::slot::is_safe_sync_id;
use crate::engine::Engine;
use crate::{Result, SyncError};

fn path_for(e: &Engine, sub: &str, id: &str) -> Result<PathBuf> {
    // Ids reach file names, so the same rule that guards the wire guards the disk.
    if !is_safe_sync_id(id) {
        return Err(SyncError::State("unsafe id".into()));
    }
    let dir = e.cfg.media_dir.as_ref().ok_or_else(|| SyncError::State("no storage directory".into()))?;
    Ok(dir.join("own").join(sub).join(format!("{id}.enc")))
}

/// ios-nse: the Notification Service Extension runs in its own process with its own media directory (the App Group cache, the one the app
/// is told about by `set_still_dir`). A sticker / emoji it ingests while the app is suspended is filed THERE while its key row lands in
/// the shared database, so the app must look there too. A file found there is adopted into the app's own directory (copied, so a sweep of
/// the cache cannot take it away). No-op where no shared directory is set (Android, desktop, the extension itself).
fn adopt_shared(e: &Engine, sub: &str, id: &str, own: &std::path::Path) -> bool {
    if own.is_file() { return true; }
    let Some(shared) = e.still_dir.lock().unwrap().clone() else { return false };
    let theirs = shared.join("own").join(sub).join(format!("{id}.enc"));
    if theirs == own || !theirs.is_file() { return false; }
    let Some(dir) = own.parent() else { return false };
    if std::fs::create_dir_all(dir).is_err() { return false; }
    let tmp = own.with_extension("tmp");
    std::fs::copy(&theirs, &tmp).and_then(|_| std::fs::rename(&tmp, own)).is_ok()
}

/// The sealed file's path (backups read it directly instead of through memory).
pub(crate) fn file_path(e: &Engine, sub: &str, id: &str) -> Option<PathBuf> {
    path_for(e, sub, id).ok().filter(|p| adopt_shared(e, sub, id, p))
}

pub(crate) fn has_file(e: &Engine, sub: &str, id: &str) -> bool {
    path_for(e, sub, id).is_ok_and(|p| adopt_shared(e, sub, id, &p))
}

/// Seal `plain` under a fresh key, write it atomically, and return the key (base64).
pub(crate) fn seal_new(e: &Engine, sub: &str, id: &str, plain: &[u8]) -> Result<String> {
    let key = blob::generate_file_key();
    let sealed = blob::encrypt_blob_bundled(key.as_ref(), plain).map_err(|er| SyncError::Crypto(er.to_string()))?;
    write_sealed(e, sub, id, &sealed)?;
    Ok(b64(key.as_ref()))
}

/// Write already-sealed bytes (verified by the caller) atomically.
pub(crate) fn write_sealed(e: &Engine, sub: &str, id: &str, sealed: &[u8]) -> Result<()> {
    let path = path_for(e, sub, id)?;
    let dir = path.parent().expect("file has a parent");
    std::fs::create_dir_all(dir).map_err(|er| SyncError::State(format!("storage: {er}")))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, sealed).map_err(|er| SyncError::State(format!("storage: {er}")))?;
    std::fs::rename(&tmp, &path).map_err(|er| SyncError::State(format!("storage: {er}")))?;
    Ok(())
}

pub(crate) fn read_sealed(e: &Engine, sub: &str, id: &str) -> Result<Vec<u8>> {
    let path = path_for(e, sub, id)?;
    adopt_shared(e, sub, id, &path);
    std::fs::read(path).map_err(|er| SyncError::State(format!("storage: {er}")))
}

/// Read and decrypt a stored file with its key.
pub(crate) fn open(e: &Engine, sub: &str, id: &str, key_b64: &str) -> Result<Vec<u8>> {
    let sealed = read_sealed(e, sub, id)?;
    open_sealed(&sealed, key_b64)
}

pub(crate) fn open_sealed(sealed: &[u8], key_b64: &str) -> Result<Vec<u8>> {
    let key = blob::file_key_from_b64(key_b64).map_err(|er| SyncError::Crypto(er.to_string()))?;
    Ok(blob::decrypt_blob_bundled(key.as_ref(), sealed).map_err(|er| SyncError::Crypto(er.to_string()))?.to_vec())
}

pub(crate) fn remove(e: &Engine, sub: &str, id: &str) {
    if let Ok(p) = path_for(e, sub, id) {
        let _ = std::fs::remove_file(p);
    }
}
