//! The iOS Share Extension's plaintext staging copies (security audit A13 / storage S-1).
//!
//! Each shared file is copied in the clear to `<group>/Library/Application Support/share-outbox/out/<uuid>-<name>` until its upload succeeds. The core's
//! own delete paths (message delete, retention, "clear storage") only recognised `.../media/outgoing/<file>`, and neither `wipe_local` nor the platform's
//! account-switch wipe removed `share-outbox`, so a failed or abandoned share left the plaintext in the App Group container indefinitely.
//!
//! - [`is_share_outbox_path`]: the second staging layout `drop_media_files` is allowed to delete (same shape check as `is_outgoing_staging_path`).
//! - [`Engine::sweep_share_outbox`]: on start, remove every `out/` file that no stored message or outbox row still points at.
//! - [`Engine::wipe_share_outbox`]: `wipe_local` (account deletion, account switch, wipe previous account) removes the whole directory.
//!
//! The directory is a sibling of the database's `cl` directory (`<Application Support>/cl/<db>`), so the core derives it from the database path; on
//! Android (no such layout) all of this is a no-op.

use std::path::{Path, PathBuf};

use crate::engine::Engine;

/// `.../share-outbox/out/<file>`, absolute, no `..`.
pub(crate) fn is_share_outbox_path(p: &str) -> bool {
    let path = Path::new(p);
    if !path.is_absolute() || p.contains("..") { return false; }
    let mut comps = path.components().rev();
    let (Some(_file), Some(dir), Some(parent)) = (comps.next(), comps.next(), comps.next()) else { return false };
    dir.as_os_str() == "out" && parent.as_os_str() == "share-outbox"
}

/// A file this young may belong to a share that has copied it but not yet stored its message row.
const MIN_AGE: std::time::Duration = std::time::Duration::from_secs(10 * 60);

impl Engine {
    /// `<Application Support>/share-outbox`, when the database lives in the iOS shared layout `<Application Support>/cl/<db>`.
    pub(crate) fn share_outbox_dir(&self) -> Option<PathBuf> {
        let cl = self.cfg.db_path.as_ref()?.parent()?;
        if cl.file_name()? != "cl" { return None; }
        Some(cl.parent()?.join("share-outbox"))
    }

    /// Remove every `out/` file that no message or outbox row references and that is at least ten minutes old. Returns how many went. Cheap (one directory
    /// listing, one indexed-free `instr` per old file): call it from a worker.
    pub fn sweep_share_outbox(&self) -> usize {
        let Some(out) = self.share_outbox_dir().map(|d| d.join("out")) else { return 0 };
        let Ok(rd) = std::fs::read_dir(&out) else { return 0 };
        let mut gone = 0;
        for e in rd.flatten() {
            let path = e.path();
            let Ok(md) = e.metadata() else { continue };
            if !md.is_file() { continue; }
            if md.modified().ok().and_then(|m| m.elapsed().ok()).is_some_and(|age| age < MIN_AGE) { continue; }
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_owned) else { continue };
            let referenced = self.with_store(|s| {
                let c = s.conn();
                ["messages", "outbox"].iter().any(|t| {
                    c.query_row(&format!("SELECT 1 FROM {t} WHERE instr(content_json, ?1) > 0 LIMIT 1"), [&name], |_| Ok(())).is_ok()
                })
            });
            if !referenced && std::fs::remove_file(&path).is_ok() { gone += 1; }
        }
        gone
    }

    /// Remove the whole share outbox (plaintext copies of everything this account shared in). Part of `wipe_local`.
    pub(crate) fn wipe_share_outbox(&self) {
        if let Some(d) = self.share_outbox_dir() { let _ = std::fs::remove_dir_all(d); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_share_outbox_out_directory_matches() {
        assert!(is_share_outbox_path("/var/mobile/Containers/Shared/AppGroup/X/Library/Application Support/share-outbox/out/3f2a-photo.jpg"));
        assert!(!is_share_outbox_path("/var/mobile/Containers/Shared/AppGroup/X/Library/Application Support/share-outbox/in-3f2a/photo.jpg"));
        assert!(!is_share_outbox_path("/x/share-outbox/out"), "the directory itself");
        assert!(!is_share_outbox_path("/x/share-outbox/out/../../cl/cl.db"));
        assert!(!is_share_outbox_path("share-outbox/out/x"));
        assert!(!is_share_outbox_path("/x/other/out/f"));
    }
}
