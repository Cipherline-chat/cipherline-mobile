//! FFI for the React Native → native migration (`cl_sync::rn_import`, `docs/MIGRATION.md`).
//! Free functions, not `ClEngine` methods: the import runs BEFORE the engine opens the database.
//! Kept in its own file so the engine module stays untouched.
use std::path::PathBuf;

use cl_sync::rn_import::{self, Outcome, RnPaths, RnSession, RunRequest};
use zeroize::{Zeroize, Zeroizing};

#[derive(uniffi::Record)]
pub struct RnPathsFfi {
    /// Android `<filesDir>/mmkv`, iOS `<Documents>/mmkv`.
    pub mmkv_dir: String,
    /// Android `<dataDir>/databases`, iOS `<Library>`.
    pub db_dir: String,
}

/// What the platform unwrapped from expo-secure-store.
#[derive(uniffi::Record)]
pub struct RnSessionFfi {
    pub user_id: String,
    pub device_id: Option<String>,
    pub access_token: String,
    pub refresh_token: String,
}

#[derive(uniffi::Record)]
pub struct RnDetectedFfi {
    pub user_id: String,
    pub has_db: bool,
    pub db_bytes: u64,
}

/// `outcome`: imported | already_imported | native_already_signed_in | native_has_other_account |
/// no_data | identity_failed | history_partial. `detail` is a short, key-free reason.
#[derive(uniffi::Record)]
pub struct RnImportReportFfi {
    pub outcome: String,
    pub detail: Option<String>,
    pub identity_imported: bool,
    pub signed_prekeys: u32,
    pub one_time_prekeys: u32,
    pub channel_keyrings: u32,
    pub conversations: u32,
    pub messages: u32,
    pub channel_messages: u32,
    pub skipped_messages: u32,
    pub reactions: u32,
    pub pins: u32,
    pub media: u32,
    pub users: u32,
    pub settings: u32,
    pub warnings: Vec<String>,
}

fn paths(p: RnPathsFfi) -> RnPaths {
    RnPaths { mmkv_dir: PathBuf::from(p.mmkv_dir), db_dir: PathBuf::from(p.db_dir) }
}

/// Cheap file check (no keys): is there RN account data for `user_id` (from the secure store)?
#[uniffi::export]
pub fn rn_import_detect(rn_paths: RnPathsFfi, user_id: String) -> Option<RnDetectedFfi> {
    rn_import::detect(&paths(rn_paths), &user_id).map(|d| RnDetectedFfi { user_id: d.user_id, has_db: d.has_db, db_bytes: d.db_bytes })
}

/// Run or resume the import into the native database at `native_db_path` (keyed by the native
/// KeyVault's 32 bytes, NOT the RN key). Both key buffers are zeroized before returning.
#[uniffi::export]
pub fn rn_import_run(master_key: Vec<u8>, session: RnSessionFfi, rn_paths: RnPathsFfi, native_db_path: String, native_db_key: Vec<u8>) -> RnImportReportFfi {
    let master = Zeroizing::new(master_key);
    let mut nk = Zeroizing::new(native_db_key);
    let fail = |m: &str| RnImportReportFfi { outcome: "identity_failed".into(), detail: Some(m.into()), identity_imported: false, signed_prekeys: 0, one_time_prekeys: 0, channel_keyrings: 0, conversations: 0, messages: 0, channel_messages: 0, skipped_messages: 0, reactions: 0, pins: 0, media: 0, users: 0, settings: 0, warnings: vec![] };
    let Ok(native_key) = <[u8; 32]>::try_from(nk.as_slice()) else { return fail("native db key must be 32 bytes") };
    nk.zeroize();
    let mut native_key = Zeroizing::new(native_key);
    let r = rn_import::run(RunRequest {
        master_key: master.as_slice(),
        session: RnSession { user_id: session.user_id, device_id: session.device_id, access_token: Zeroizing::new(session.access_token), refresh_token: Zeroizing::new(session.refresh_token) },
        paths: paths(rn_paths),
        native_db: PathBuf::from(native_db_path),
        native_key: *native_key,
    });
    native_key.zeroize();
    let (outcome, detail) = match r.outcome {
        Outcome::Imported => ("imported", None),
        Outcome::AlreadyImported => ("already_imported", None),
        Outcome::NativeAlreadySignedIn => ("native_already_signed_in", None),
        Outcome::NativeHasOtherAccount => ("native_has_other_account", None),
        Outcome::NoData => ("no_data", None),
        Outcome::IdentityFailed(m) => ("identity_failed", Some(m)),
        Outcome::HistoryPartial(m) => ("history_partial", Some(m)),
    };
    let h = r.history;
    RnImportReportFfi {
        outcome: outcome.into(), detail, identity_imported: r.identity_imported, signed_prekeys: r.signed_prekeys, one_time_prekeys: r.one_time_prekeys, channel_keyrings: r.channel_keyrings,
        conversations: h.conversations, messages: h.messages, channel_messages: h.channel_messages, skipped_messages: h.skipped_messages, reactions: h.reactions, pins: h.pins, media: h.media, users: h.users, settings: h.settings,
        warnings: r.warnings,
    }
}

/// Delete RN's on-disk data once the import is `done` for this user. Returns files removed.
/// The platform removes its own secure-store entries / Keystore alias afterwards.
#[uniffi::export]
pub fn rn_import_cleanup(rn_paths: RnPathsFfi, user_id: String, native_db_path: String, native_db_key: Vec<u8>) -> u32 {
    let nk = Zeroizing::new(native_db_key);
    let Ok(key) = <[u8; 32]>::try_from(nk.as_slice()) else { return 0 };
    let key = Zeroizing::new(key);
    rn_import::cleanup(&paths(rn_paths), &user_id, &PathBuf::from(native_db_path), &key) as u32
}
