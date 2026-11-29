//! Phase 6: take over the React Native app's data when the native app updates it in place
//! (same app id, same signer). See `docs/MIGRATION.md` for the format and mapping tables.
//!
//! Contract:
//! - RN files are only ever READ here (the RN SQLCipher DB is opened read-only). Nothing is
//!   deleted except by [`cleanup`], which the platform calls once the import is `done` and has
//!   aged.
//! - **Phase I** (identity + session) is all-or-nothing in one native transaction; any failure
//!   writes nothing and the app falls back to the normal sign-in.
//! - **Phase H** (history, settings) is best effort and resumable: every insert is idempotent,
//!   a failure leaves `rn_import = identity` so the next launch retries (three attempts).
//! - Key material is held in `Zeroizing` buffers and never logged; the report carries counts and
//!   short reasons only.
mod history;
mod identity;
pub mod mmkv;

use std::path::{Path, PathBuf};

use cl_crypto::kdf;
use cl_store::{repo, Store};
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

pub use history::HistoryStats;

const STATE_KEY: &str = "rn_import";
const ATTEMPTS_KEY: &str = "rn_import_attempts";
const MAX_HISTORY_ATTEMPTS: u32 = 3;

/// Where the RN app's files are (platform glue fills this in).
#[derive(Clone, Debug)]
pub struct RnPaths {
    /// Android `<filesDir>/mmkv`, iOS `<Documents>/mmkv`.
    pub mmkv_dir: PathBuf,
    /// Android `<dataDir>/databases`, iOS `<Library>`.
    pub db_dir: PathBuf,
}

impl RnPaths {
    pub fn db_file(&self, user_id: &str) -> PathBuf {
        self.db_dir.join(format!("cl-{user_id}.db"))
    }
}

/// What the platform could unwrap from expo-secure-store.
pub struct RnSession {
    pub user_id: String,
    pub device_id: Option<String>,
    pub access_token: Zeroizing<String>,
    pub refresh_token: Zeroizing<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Detected {
    pub user_id: String,
    pub has_db: bool,
    pub db_bytes: u64,
}

/// Cheap file-level check (no keys, no crypto): is there RN account data for `user_id`?
pub fn detect(paths: &RnPaths, user_id: &str) -> Option<Detected> {
    if user_id.is_empty() || user_id.contains(['/', '\\']) || user_id.contains("..") {
        return None;
    }
    let keys_file = paths.mmkv_dir.join(identity::keys_instance(user_id));
    if !keys_file.is_file() {
        return None;
    }
    let db = paths.db_file(user_id);
    let db_bytes = std::fs::metadata(&db).map(|m| m.len()).unwrap_or(0);
    Some(Detected { user_id: user_id.to_owned(), has_db: db_bytes > 0, db_bytes })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Identity imported and history finished (or there was none).
    Imported,
    /// A previous run already finished (or gave up); nothing done.
    AlreadyImported,
    /// The native database is already signed in as this same account; nothing imported.
    NativeAlreadySignedIn,
    /// The native database belongs to another account; RN data left alone.
    NativeHasOtherAccount,
    /// No RN account data found.
    NoData,
    /// Phase I failed; nothing was written. Reason is a short, key-free message.
    IdentityFailed(String),
    /// Identity imported but history did not finish; will be retried on the next launch
    /// (unless attempts ran out).
    HistoryPartial(String),
}

#[derive(Clone, Debug)]
pub struct Report {
    pub outcome: Outcome,
    pub identity_imported: bool,
    pub signed_prekeys: u32,
    pub one_time_prekeys: u32,
    pub channel_keyrings: u32,
    pub history: HistoryStats,
    pub warnings: Vec<String>,
}

impl Report {
    fn empty(outcome: Outcome) -> Self {
        Self { outcome, identity_imported: false, signed_prekeys: 0, one_time_prekeys: 0, channel_keyrings: 0, history: HistoryStats::default(), warnings: vec![] }
    }
}

pub struct RunRequest<'a> {
    pub master_key: &'a [u8],
    pub session: RnSession,
    pub paths: RnPaths,
    pub native_db: PathBuf,
    pub native_key: [u8; 32],
}

fn hkdf32(ikm: &[u8], info: &str) -> Zeroizing<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(Some(&[]), ikm);
    let mut out = Zeroizing::new([0u8; 32]);
    hk.expand(info.as_bytes(), out.as_mut()).expect("32 bytes");
    out
}

/// The three keys RN derived from the master key for one account (derive.ts).
pub(crate) struct RnKeys {
    /// 64 hex chars — SQLCipher passphrase.
    pub db_passphrase: Zeroizing<String>,
    /// First 32 hex chars of the identity key — MMKV `cl-keys-<uid>`.
    pub keys_mmkv: Zeroizing<String>,
    /// First 32 base64 chars of the kv key — MMKV `cl-kv-<uid>`.
    pub kv_mmkv: Zeroizing<String>,
}

pub(crate) fn rn_keys(master: &[u8], user_id: &str) -> Option<RnKeys> {
    let master: Zeroizing<[u8; 32]> = Zeroizing::new(master.try_into().ok()?);
    let account = kdf::user_subkey(&master, user_id);
    let db = hkdf32(&account[..], "cl-mobile/db/v1");
    let ident = hkdf32(&account[..], "cl-mobile/identity/v1");
    let kv = hkdf32(&account[..], "cl-mobile/kv/v1");
    let hex_of = |b: &[u8]| Zeroizing::new(cl_crypto::encoding::hex(b));
    let ident_hex = hex_of(&ident[..]);
    let kv_b64 = Zeroizing::new(cl_crypto::encoding::b64(&kv[..]));
    Some(RnKeys {
        db_passphrase: hex_of(&db[..]),
        keys_mmkv: Zeroizing::new(ident_hex[..32].to_owned()),
        kv_mmkv: Zeroizing::new(kv_b64[..32].to_owned()),
    })
}

fn now_ms() -> i64 {
    cl_net::api::now_ms()
}

/// Run (or resume) the import. Never panics on bad input; never touches RN files.
pub fn run(req: RunRequest<'_>) -> Report {
    let uid = req.session.user_id.clone();
    if detect(&req.paths, &uid).is_none() {
        return Report::empty(Outcome::NoData);
    }
    let mut store = match Store::open(&req.native_db, &req.native_key) {
        Ok(s) => s,
        Err(e) => return Report::empty(Outcome::IdentityFailed(format!("native database: {e}"))),
    };
    let (state, native_user, attempts) = {
        let c = store.conn();
        let g = |k: &str| repo::meta_get(c, k).ok().flatten();
        (g(STATE_KEY), g("user_id"), g(ATTEMPTS_KEY).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0))
    };
    match (state.as_deref(), native_user.as_deref()) {
        (Some("done" | "history_gave_up"), _) => return Report::empty(Outcome::AlreadyImported),
        (None, Some(u)) if u == uid => return Report::empty(Outcome::NativeAlreadySignedIn),
        (None, Some(_)) => return Report::empty(Outcome::NativeHasOtherAccount),
        (Some(_), Some(u)) if u != uid => return Report::empty(Outcome::NativeHasOtherAccount),
        _ => {}
    }

    let Some(keys) = rn_keys(req.master_key, &uid) else {
        return Report::empty(Outcome::IdentityFailed("master key is not 32 bytes".into()));
    };
    let mut report = Report::empty(Outcome::Imported);

    // ── Phase I ─────────────────────────────────────────────────────────────────────────
    if state.is_none() {
        match identity::import(&mut store, &req.paths, &keys, &req.session) {
            Ok(summary) => {
                report.identity_imported = true;
                report.signed_prekeys = summary.signed_prekeys;
                report.one_time_prekeys = summary.one_time_prekeys;
                report.channel_keyrings = summary.channel_keyrings;
                report.warnings.extend(summary.warnings);
            }
            Err(msg) => return Report::empty(Outcome::IdentityFailed(msg)),
        }
    } else {
        report.identity_imported = true;
    }

    // ── Phase H ─────────────────────────────────────────────────────────────────────────
    let _ = store.tx(|c| repo::meta_set(c, ATTEMPTS_KEY, &(attempts + 1).to_string()));
    match history::import(&mut store, &req.paths, &keys, &uid) {
        Ok(stats) => {
            report.history = stats.clone();
            let _ = store.tx(|c| {
                repo::meta_set(c, STATE_KEY, "done")?;
                repo::meta_set(c, "rn_import_at_ms", &now_ms().to_string())?;
                repo::meta_set(c, "rn_import_report", &format!("history {stats:?}"))
            });
            report.warnings.extend(stats.warnings.clone());
        }
        Err((stats, msg)) => {
            report.history = stats;
            report.outcome = Outcome::HistoryPartial(msg);
            if attempts + 1 >= MAX_HISTORY_ATTEMPTS {
                let _ = store.tx(|c| repo::meta_set(c, STATE_KEY, "history_gave_up"));
            }
        }
    }
    report
}

/// Delete the RN app's on-disk data for `user_id` — only when the native database says the
/// import is `done` for that same user. Returns the number of files removed. The platform
/// removes its own secure-store entries / Keystore alias afterwards.
pub fn cleanup(paths: &RnPaths, user_id: &str, native_db: &Path, native_key: &[u8; 32]) -> usize {
    let Ok(store) = Store::open(native_db, native_key) else { return 0 };
    let c = store.conn();
    let done = repo::meta_get(c, STATE_KEY).ok().flatten().as_deref() == Some("done");
    let same = repo::meta_get(c, "user_id").ok().flatten().as_deref() == Some(user_id);
    if !done || !same || detect(paths, user_id).is_none() {
        return 0;
    }
    let mut files = vec![];
    for suffix in ["", "-wal", "-shm", "-journal"] {
        files.push(paths.db_dir.join(format!("cl-{user_id}.db{suffix}")));
    }
    for id in [identity::keys_instance(user_id), history::kv_instance(user_id)] {
        files.push(paths.mmkv_dir.join(&id));
        files.push(paths.mmkv_dir.join(format!("{id}.crc")));
    }
    files.into_iter().filter(|f| std::fs::remove_file(f).is_ok()).count()
}

#[cfg(test)]
mod tests;
