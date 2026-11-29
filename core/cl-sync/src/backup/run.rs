//! One backup run into a local `.enc` file — desktop `runSingleFileBackup`.
use std::fs::OpenOptions;
use std::path::Path;

use cl_crypto::backup_container::{ByteSource, KeyMaterial};
use cl_crypto::backup_v4::{is_container, open_any, Opened, WriterV4};

use super::io::{FileSink, FileSource};
use super::plan::Plan;
use super::{BackupError, Result};

/// Superseded bytes past this share of the file trigger a compaction (fresh write + atomic rename).
const COMPACT_DEAD_PERCENT: u64 = 30;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunOutcome {
    /// The vault fingerprint matched the file's: nothing was written.
    pub skipped: bool,
    pub generation: u64,
    pub bytes: u64,
    pub dead_bytes: u64,
    pub records: u32,
    pub updated: u32,
    pub carried: u32,
    pub compacted: bool,
    pub created_at: String,
}

fn io_err(e: std::io::Error) -> BackupError {
    BackupError::Io(e.to_string())
}

/// Write `plan` as a fresh container to `path` through a temp file + atomic rename.
fn write_fresh(path: &Path, km: KeyMaterial, plan: &Plan, created_at: &str) -> Result<RunOutcome> {
    let tmp = path.with_extension("enc.tmp");
    let _ = std::fs::remove_file(&tmp);
    let file = OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&tmp).map_err(io_err)?;
    let mut sink = FileSink::new(file).map_err(io_err)?;
    let mut w = WriterV4::create(&mut sink, km)?;
    for s in &plan.specs {
        match s.load() {
            Some(bytes) => w.add_bytes(&s.id, &bytes, Some(&s.hash))?,
            None => continue, // a blob whose file is gone: left out
        }
    }
    let done = w.finish(&plan.user_id, &plan.fingerprint, created_at)?;
    sink.sync().map_err(io_err)?;
    drop(sink);
    std::fs::rename(&tmp, path).map_err(io_err)?;
    Ok(RunOutcome {
        skipped: false,
        generation: done.index.generation,
        bytes: done.bytes,
        dead_bytes: done.dead_bytes,
        records: done.index.records.len() as u32,
        updated: done.index.records.len() as u32,
        carried: 0,
        compacted: false,
        created_at: created_at.to_owned(),
    })
}

/// Back `plan` up to `path`.
///
/// - No file yet: a fresh container with a fresh key.
/// - A file for the same account: skip when the fingerprint matches; otherwise update a v4 file in
///   place (a v3 file gets one fresh v4 write — its header is shorter, so it cannot be resumed).
/// - A file with another passphrase, another account, or that is not a backup: refused, and
///   NEVER overwritten.
pub fn run_backup(path: &Path, password: &str, plan: &Plan, created_at: &str) -> Result<RunOutcome> {
    let exists = path.metadata().map(|m| m.len() > 0).unwrap_or(false);
    if !exists {
        return write_fresh(path, KeyMaterial::fresh(password), plan, created_at);
    }
    let source = FileSource(std::fs::File::open(path).map_err(io_err)?);
    let head = source.read(0, 3.min(source.size()? as usize))?;
    if !is_container(&head) {
        return Err(BackupError::NotABackup);
    }
    let opened = open_any(&source, password, None).map_err(|e| match BackupError::from(e) {
        BackupError::WrongPassphrase => BackupError::FolderHoldsOtherBackup,
        e => e,
    })?;
    if opened.user_id() != plan.user_id {
        return Err(BackupError::FolderHoldsOtherBackup);
    }
    if opened.fingerprint() == plan.fingerprint {
        return Ok(RunOutcome {
            skipped: true,
            generation: opened.generation(),
            bytes: opened.size(),
            dead_bytes: opened.dead_bytes(),
            records: opened.records().len() as u32,
            created_at: opened.created_at().to_owned(),
            ..Default::default()
        });
    }
    let km = opened.key_material().clone();
    let v4 = match opened {
        Opened::V4(v) => v,
        Opened::V3(_) => {
            // v3 → one fresh v4 write, same key (the passphrase did not change).
            drop(source);
            return write_fresh(path, km, plan, created_at);
        }
    };
    drop(source);
    let file = OpenOptions::new().read(true).write(true).open(path).map_err(io_err)?;
    let mut sink = FileSink::new(file).map_err(io_err)?;
    let mut w = WriterV4::resume(&mut sink, &v4);
    let (mut updated, mut carried) = (0u32, 0u32);
    for s in &plan.specs {
        if w.previous_hash(&s.id) == Some(s.hash.as_str()) {
            w.carry(&s.id)?;
            carried += 1;
        } else if let Some(bytes) = s.load() {
            w.add_bytes(&s.id, &bytes, Some(&s.hash))?;
            updated += 1;
        } else if w.previous_hash(&s.id).is_some() {
            // The file is gone now but the backup still holds an older copy: keep it.
            w.carry(&s.id)?;
            carried += 1;
        }
    }
    let done = w.finish(&plan.user_id, &plan.fingerprint, created_at)?;
    sink.sync().map_err(io_err)?;
    drop(sink);
    if done.bytes > 0 && done.dead_bytes * 100 > done.bytes * COMPACT_DEAD_PERCENT {
        let mut out = write_fresh(path, v4.key_material.clone(), plan, created_at)?;
        out.compacted = true;
        return Ok(out);
    }
    Ok(RunOutcome {
        skipped: false,
        generation: done.index.generation,
        bytes: done.bytes,
        dead_bytes: done.dead_bytes,
        records: done.index.records.len() as u32,
        updated,
        carried,
        compacted: false,
        created_at: created_at.to_owned(),
    })
}
