//! A DIFFERENT account signing in (or signing up) on a phone that still holds another account's
//! local data.
//!
//! Signing out keeps the keys and history (so signing back in as the same account is instant and
//! loses nothing). The store is bound to one account (`user_id`), so a different account cannot
//! simply use it. The owner's rule: ask, and on confirm erase the previous account's local data
//! and continue; the previous account itself is NOT deleted (it still exists on the server, and
//! signing in again re-syncs whatever the server still holds).
//!
//! Flow (the UI never string-matches): the engine returns [`SyncError::AccountSwitchRequired`] and
//! parks the sign-in it was about to finish; the UI shows the confirmation and calls
//! [`Engine::confirm_account_switch`] (wipe + finish) or [`Engine::cancel_account_switch`]
//! (drop the parked sign-in; fields stay as typed). Sign-UP always creates a new account, so the
//! UI asks BEFORE the form is submitted ([`Engine::previous_account`]) and calls
//! [`Engine::wipe_previous_account`] on confirm.
//!
//! What a wipe erases (everything of the old account the core holds):
//! - the SQLCipher database: every table (messages, conversations, users, reactions, outbox =
//!   pending sends, drafts, media index + per-file keys, pins, own-sync slots, saved/personal
//!   emojis and GIFs, achievements, identity pins, prekeys, franking) and `meta` (device id,
//!   identity seed = the Signal identity, tokens, registration id, per-account settings incl.
//!   notification rules and push registration markers); the file is checkpointed and vacuumed;
//! - `media_dir` (encrypted attachment, avatar, emoji and own-sync caches);
//! - all in-memory per-account state (rosters, presence, typing, receipts, calls, history
//!   transfer, own-sync scheduling, achievements runtime, send limiter, coverage);
//! - the HTTP session (tokens + device id).
//! Kept on purpose: a pending referral/invite link (it belongs to the person using the phone, not
//! to the previous account) and the "clipboard checked" install marker.
use cl_net::TokenPair;

use crate::engine::{keys as k, Engine, SignInStep};
use crate::{Result, SyncError};

/// The `meta` rows that survive a wipe.
const KEEP_META: &[&str] = &["setting:attr.pending_ref_v1", "setting:attr.pending_invite_v1", "setting:attr.clipboard_checked_v1"];
/// Cached username of the account the store is bound to (to say whose data is on the phone).
pub(crate) const ACCOUNT_USERNAME: &str = "account_username";

/// A sign-in held back until the person confirms.
pub(crate) enum PendingSwitch {
    /// The server issued a session for the new account; not yet saved.
    Tokens { user_id: String, tokens: TokenPair, link: Option<Resume> },
    /// The password was right but a 2FA code is still to be typed: resume that step after the wipe.
    Step(SignInStep),
}

/// What a held-back sign-in still has to do once the wipe is done.
#[derive(Clone)]
pub(crate) enum Resume {
    /// A QR sign-in: the approver signed `cand`'s identity key (generated for this attempt). After the
    /// wipe `cand` becomes the live identity, and the QR session is purged server-side.
    Link { link_id: String, cand: std::sync::Arc<crate::account::Candidate> },
    /// A just-verified sign-up (reached through an unverified sign-in): open the first-run setup.
    SignUp { done: crate::signup::SignUpDone, referral: Option<String>, referrer: Option<(String, Option<i64>)> },
}

/// Whose data is on the phone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviousAccount {
    pub user_id: String,
    pub username: Option<String>,
}

/// `user_id` from a `pending_2fa_token` JWT payload, WITHOUT verifying it (the server verifies it
/// when the code is submitted; this only lets the UI ask earlier). None if it does not parse.
pub(crate) fn pending_token_user(token: &str) -> Option<String> {
    let payload = token.split('.').nth(1)?;
    let bytes = cl_crypto::encoding::from_b64_node(payload);
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get("user_id").and_then(|u| u.as_str()).map(str::to_owned).filter(|u| !u.is_empty())
}

impl Engine {
    /// The account whose data this signed-out phone still holds, if any.
    pub fn previous_account(&self) -> Option<PreviousAccount> {
        let user_id = self.user_id()?;
        if self.api.tokens().is_some() {
            return None;
        }
        Some(PreviousAccount { user_id, username: self.meta(ACCOUNT_USERNAME).ok().flatten().filter(|u| !u.is_empty()) })
    }

    /// Let `user_id` through, or park `pending` and report [`SyncError::AccountSwitchRequired`].
    pub(crate) fn gate_account(&self, user_id: &str, pending: PendingSwitch) -> Result<()> {
        let existing = self.meta(k::USER_ID)?;
        match existing {
            Some(e) if e != user_id => {
                *self.pending_switch.lock().unwrap() = Some(pending);
                Err(SyncError::AccountSwitchRequired)
            }
            _ => Ok(()),
        }
    }

    /// Best effort: remember this account's username so a later switch can name it.
    pub(crate) fn remember_username(&self) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let e = self.arc();
        tokio::spawn(async move {
            let _ = e.my_profile().await;
        });
    }

    /// The person confirmed: erase the previous account's local data and finish the parked
    /// sign-in. Returns the step the sign-in is now at.
    pub async fn confirm_account_switch(&self) -> Result<SignInStep> {
        let pending = self.pending_switch.lock().unwrap().take().ok_or_else(|| SyncError::State("There is no sign-in waiting. Please sign in again.".into()))?;
        self.wipe_local()?;
        match pending {
            PendingSwitch::Step(step) => Ok(step),
            PendingSwitch::Tokens { user_id, tokens, link } => {
                self.finish_sign_in_with(&user_id, tokens, link.clone()).await?;
                match link {
                    Some(Resume::Link { link_id, .. }) => {
                        // The QR session's own purge (what a non-switch `link_confirm` does).
                        let _: std::result::Result<serde_json::Value, _> =
                            self.api.request(cl_net::reqwest::Method::DELETE, &format!("/link/sessions/{link_id}"), None::<&()>, true).await;
                    }
                    Some(Resume::SignUp { done, referral, referrer }) => {
                        let r = referrer.as_ref().map(|(n, d)| (n.as_str(), d.map(|d| d.clamp(0, 9999) as u32)));
                        self.begin_onboarding(&user_id, &done, referral.as_deref(), r, cl_net::api::now_ms());
                    }
                    None => {}
                }
                Ok(SignInStep::SignedIn)
            }
        }
    }

    /// Cancel: drop the parked sign-in (and end the session the server just issued for it). The
    /// phone's data is untouched.
    pub async fn cancel_account_switch(&self) {
        let pending = self.pending_switch.lock().unwrap().take();
        if let Some(PendingSwitch::Tokens { tokens, .. }) = pending {
            let _ = self.api.logout(&tokens.refresh).await;
        }
    }

    /// Erase the previous account's local data now (the sign-UP path: a new account is always a
    /// different one). Refuses while signed in.
    pub async fn wipe_previous_account(&self) -> Result<()> {
        if self.api.tokens().is_some() {
            return Err(SyncError::State("Sign out first.".into()));
        }
        self.pending_switch.lock().unwrap().take();
        self.wipe_local()
    }

    /// The erase itself (see the module docs for the inventory).
    pub(crate) fn wipe_local(&self) -> Result<()> {
        self.stop();
        self.api.set_tokens(None);
        self.api.set_device_id(None);
        // No UI reader may hold a snapshot of the old account while its pages are scrubbed
        // (a live snapshot also stops the WAL from being truncated). Reads taken during the wipe
        // go through the writer and queue behind it.
        // A reader that is still in flight after the wait (a starved phone) is given a few more
        // chances before the wipe goes on; the store then refuses to call itself wiped while a
        // snapshot is live (`checkpoint_truncate_settled`), so a slow reader fails the wipe loudly
        // instead of leaving old rows behind.
        if let Some(r) = &self.readers {
            for _ in 0..3 {
                if r.close() {
                    break;
                }
            }
        }
        let wiped = {
            let mut s = self.store.lock().unwrap();
            s.wipe_all(KEEP_META)
        };
        if let Some(r) = &self.readers {
            r.reopen();
        }
        wiped?;
        if let Some(dir) = &self.cfg.media_dir {
            let _ = std::fs::remove_dir_all(dir);
            let _ = std::fs::create_dir_all(dir);
        }
        // A13: the iOS Share Extension's plaintext copies of everything this account shared in.
        self.wipe_share_outbox();
        self.reset_session_state();
        crate::session_reset::reset_process_state_on_session_end();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;
    use cl_store::repo;

    fn engine(dir: Option<std::path::PathBuf>) -> std::sync::Arc<Engine> {
        engine_at(dir, None)
    }

    fn engine_at(dir: Option<std::path::PathBuf>, db_path: Option<std::path::PathBuf>) -> std::sync::Arc<Engine> {
        Engine::open(EngineConfig {
            db_path,
            db_key: [9; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(),
                ws_url: "ws://127.0.0.1:1/v1/ws".into(),
                app_version: "0.2.0".into(),
                platform: "android".into(),
                attest_secret: None,
                extra_roots_pem: None,
                resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: dir,
        })
        .unwrap()
    }

    fn tok(n: &str) -> TokenPair {
        TokenPair { access: format!("a-{n}"), refresh: format!("r-{n}") }
    }

    /// Account A signed in, signed out (tokens gone, data kept), with data of every kind.
    fn signed_out_a(e: &Engine) {
        e.persist_session("user-a", tok("a")).unwrap();
        e.with_store(|s| {
            let c = s.conn();
            repo::meta_set(c, k::DEVICE_ID, "dev-a").unwrap();
            repo::meta_set(c, k::IDENTITY_SEED, "deadbeef").unwrap();
            repo::meta_set(c, ACCOUNT_USERNAME, "alice").unwrap();
            repo::meta_set(c, "setting:notif.enabled", "false").unwrap();
            repo::meta_set(c, "setting:attr.pending_ref_v1", "{\"code\":\"X\"}").unwrap();
            repo::upsert_conversation(c, &cl_store::repo::Conversation { id: "conv-1".into(), kind: "dm".into(), title: None, other_user_id: Some("bob".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap();
        });
        e.with_store(|s| s.conn().execute("INSERT INTO outbox (id, conversation_id, content_json, sent_at, attempts, next_attempt_ms) VALUES ('o1','conv-1','{}','2026-01-01',0,0)", []).unwrap());
        e.api.set_tokens(None);
        e.with_store(|s| {
            repo::meta_delete(s.conn(), k::ACCESS).unwrap();
            repo::meta_delete(s.conn(), k::REFRESH).unwrap();
        });
    }

    fn convs(e: &Engine) -> usize {
        e.with_store(|s| repo::conversations(s.conn()).unwrap().len())
    }

    #[test]
    fn the_same_account_signing_back_in_is_let_through_and_keeps_its_data() {
        let e = engine(None);
        signed_out_a(&e);
        assert_eq!(e.previous_account(), Some(PreviousAccount { user_id: "user-a".into(), username: Some("alice".into()) }));
        e.gate_account("user-a", PendingSwitch::Tokens { user_id: "user-a".into(), tokens: tok("a2"), link: None }).expect("same account: no prompt");
        assert!(e.pending_switch.lock().unwrap().is_none());
        e.persist_session("user-a", tok("a2")).unwrap();
        assert_eq!(convs(&e), 1);
        assert_eq!(e.meta(k::IDENTITY_SEED).unwrap().as_deref(), Some("deadbeef"));
        assert_eq!(e.meta(k::DEVICE_ID).unwrap().as_deref(), Some("dev-a"));
        assert!(e.previous_account().is_none(), "signed in again: nothing is 'previous'");
    }

    #[test]
    fn a_different_account_without_confirmation_is_refused_with_the_typed_outcome_and_nothing_changes() {
        let e = engine(None);
        signed_out_a(&e);
        let err = e.gate_account("user-b", PendingSwitch::Tokens { user_id: "user-b".into(), tokens: tok("b"), link: None }).unwrap_err();
        assert!(matches!(err, SyncError::AccountSwitchRequired));
        assert!(e.pending_switch.lock().unwrap().is_some(), "the sign-in is parked, not lost");
        assert_eq!(e.user_id().as_deref(), Some("user-a"));
        assert_eq!(convs(&e), 1);
        assert!(e.api.tokens().is_none());
    }

    #[test]
    fn cancelling_leaves_the_previous_data_and_drops_the_parked_sign_in() {
        let e = engine(None);
        signed_out_a(&e);
        let _ = e.gate_account("user-b", PendingSwitch::Tokens { user_id: "user-b".into(), tokens: tok("b"), link: None });
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(e.cancel_account_switch());
        assert!(e.pending_switch.lock().unwrap().is_none());
        assert_eq!(convs(&e), 1);
        assert_eq!(e.user_id().as_deref(), Some("user-a"));
    }

    #[test]
    fn after_the_wipe_the_new_account_starts_clean_and_nothing_of_the_old_one_is_left() {
        let dir = std::env::temp_dir().join(format!("cl-switch-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("avatars")).unwrap();
        std::fs::write(dir.join("avatars/x.enc"), b"old").unwrap();
        std::fs::write(dir.join("att.enc"), b"old").unwrap();
        let e = engine(Some(dir.clone()));
        signed_out_a(&e);
        e.with_store(|s| s.conn().execute("PRAGMA foreign_keys", []).ok());
        let _ = e.gate_account("user-b", PendingSwitch::Tokens { user_id: "user-b".into(), tokens: tok("b"), link: None });
        e.wipe_local().unwrap();
        assert_eq!(convs(&e), 0);
        assert_eq!(e.with_store(|s| s.conn().query_row("SELECT count(*) FROM outbox", [], |r| r.get::<_, i64>(0)).unwrap()), 0);
        for key in [k::USER_ID, k::DEVICE_ID, k::IDENTITY_SEED, k::ACCESS, k::REFRESH, ACCOUNT_USERNAME, "setting:notif.enabled"] {
            assert_eq!(e.meta(key).unwrap(), None, "{key} must be gone");
        }
        assert_eq!(e.with_store(|s| s.conn().query_row("SELECT count(*) FROM prekeys", [], |r| r.get::<_, i64>(0)).unwrap()), 0);
        // The carried referral link is the phone user's, not the old account's.
        assert!(e.meta("setting:attr.pending_ref_v1").unwrap().is_some());
        assert!(!dir.join("avatars/x.enc").exists() && !dir.join("att.enc").exists());
        // B proceeds: the gate no longer objects, and B's session is saved.
        e.gate_account("user-b", PendingSwitch::Tokens { user_id: "user-b".into(), tokens: tok("b"), link: None }).unwrap();
        e.persist_session("user-b", tok("b")).unwrap();
        assert_eq!(e.user_id().as_deref(), Some("user-b"));
        assert!(e.api.tokens().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A13: the iOS Share Extension's plaintext copies live in `<Application Support>/share-outbox/out`, a sibling of the database's `cl` directory.
    fn shared_layout() -> (tempfile::TempDir, std::path::PathBuf, std::sync::Arc<Engine>) {
        let d = tempfile::tempdir().unwrap();
        let cl = d.path().join("Library/Application Support/cl");
        std::fs::create_dir_all(&cl).unwrap();
        let out = d.path().join("Library/Application Support/share-outbox/out");
        std::fs::create_dir_all(&out).unwrap();
        let e = engine_at(None, Some(cl.join("core.db")));
        (d, out, e)
    }

    #[test]
    fn the_wipe_removes_the_share_extensions_plaintext_copies() {
        let (_d, out, e) = shared_layout();
        signed_out_a(&e);
        std::fs::write(out.join("11111111-secret.pdf"), b"PLAINTEXT-OF-A-SHARED-FILE").unwrap();
        e.wipe_local().unwrap();
        assert!(!out.exists() && !out.parent().unwrap().exists(), "share-outbox is gone with the rest of the account");
    }

    #[test]
    fn the_sweep_keeps_what_a_queued_message_points_at_and_removes_the_rest() {
        let (_d, out, e) = shared_layout();
        signed_out_a(&e);
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let mk = |name: &str, age_old: bool| {
            let p = out.join(name);
            std::fs::write(&p, b"x").unwrap();
            if age_old { std::fs::File::options().write(true).open(&p).unwrap().set_modified(old).unwrap(); }
            p
        };
        let queued = mk("aaaa-queued.pdf", true);
        let orphan = mk("bbbb-orphan.pdf", true);
        let fresh = mk("cccc-fresh.pdf", false);
        e.with_store(|s| s.conn().execute("INSERT INTO outbox (id, conversation_id, content_json, sent_at, attempts, next_attempt_ms) VALUES ('o2','conv-1',?1,'2026-01-01',0,0)", [format!("{{\"_local_path\":\"{}\"}}", queued.display())]).unwrap());
        assert_eq!(e.sweep_share_outbox(), 1);
        assert!(queued.exists(), "still queued for upload: never touched");
        assert!(!orphan.exists(), "nothing points at it any more: gone");
        assert!(fresh.exists(), "younger than ten minutes: a share may be mid-copy");
    }

    #[test]
    fn deleting_a_message_removes_its_share_outbox_copy() {
        let (_d, out, e) = shared_layout();
        signed_out_a(&e);
        let f = out.join("dddd-photo.jpg");
        std::fs::write(&f, b"PLAINTEXT").unwrap();
        e.drop_media_files("m-none", &format!("{{\"_local_path\":\"{}\"}}", f.display()));
        assert!(!f.exists());
    }

    #[test]
    fn the_wipe_on_a_file_database_closes_the_readers_and_leaves_no_wal_behind() {
        let dir = std::env::temp_dir().join(format!("cl-switch-wal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("core.db");
        let e = engine_at(None, Some(db.clone()));
        assert!(e.readers.is_some(), "a file database gets the read pool");
        signed_out_a(&e);
        // The UI has been reading: a pooled reader exists and sees the old account.
        assert_eq!(e.with_read(|r| repo::conversations(r.conn()).unwrap().len()), 1);
        assert_eq!(e.user_id().as_deref(), Some("user-a"));
        let wal = std::path::PathBuf::from(format!("{}-wal", db.display()));
        assert!(std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0) > 0, "the old account's rows are in the log before the wipe");

        e.wipe_local().unwrap();

        assert_eq!(std::fs::metadata(&wal).map(|m| m.len()).unwrap_or(0), 0, "the -wal file must be empty after the wipe");
        assert_eq!(e.with_store(|s| s.conn().query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0)).unwrap()), 0);
        // The reader pool is open again and sees the new (empty) state, not a stale snapshot.
        assert!(!e.readers.as_ref().unwrap().is_closed());
        assert_eq!(e.with_read(|r| repo::conversations(r.conn()).unwrap().len()), 0);
        assert_eq!(e.user_id(), None);
        // Read-your-writes straight after: the next account's first write is visible to the next read.
        e.persist_session("user-b", tok("b")).unwrap();
        assert_eq!(e.user_id().as_deref(), Some("user-b"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_wipe_with_a_reader_still_holding_the_old_data_fails_loudly_instead_of_looking_done() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("core.db");
        let e = engine_at(None, Some(db.clone()));
        signed_out_a(&e);
        // A reader that is not part of the pool (a stuck read) holds a snapshot of account A.
        let held = cl_store::ReadPool::for_tests(&db, &[9; 32]);
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let (started_tx, started_rx) = std::sync::mpsc::channel::<()>();
        let h = std::thread::spawn(move || {
            held.with(|c| {
                c.execute_batch("BEGIN").unwrap();
                c.query_row("SELECT count(*) FROM conversations", [], |r| r.get::<_, i64>(0)).unwrap();
                started_tx.send(()).unwrap();
                let _ = rx.recv();
                let _ = c.execute_batch("COMMIT");
            });
        });
        started_rx.recv().unwrap();
        assert!(e.wipe_local().is_err(), "a live snapshot of the old account must fail the wipe, not pass silently");
        tx.send(()).unwrap();
        h.join().unwrap();
        // Once the reader lets go, the wipe completes.
        e.wipe_local().unwrap();
        assert_eq!(convs(&e), 0);
    }

    fn seed_old_identity(e: &Engine) -> String {
        e.with_store(|s| {
            repo::meta_set(s.conn(), k::REGISTRATION_ID, "77").unwrap();
            repo::put_prekey(s.conn(), "spk", &cl_store::repo::StoredPrekey { id: 1, private: zeroize::Zeroizing::new([7u8; 32]), pub_b64: "old-spk".into(), sig_b64: Some("s".into()) }, 1).unwrap();
        });
        e.meta(k::IDENTITY_SEED).unwrap().unwrap()
    }

    fn rt() -> tokio::runtime::Runtime { tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap() }

    fn link_of(c: &std::sync::Arc<crate::account::Candidate>) -> Option<Resume> { Some(Resume::Link { link_id: "L".into(), cand: c.clone() }) }

    #[test]
    fn a_qr_attempt_that_is_cancelled_or_killed_leaves_the_old_identity_live() {
        let e = engine(None);
        signed_out_a(&e);
        let old = seed_old_identity(&e);
        // Starting a QR attempt only generates an in-memory candidate: nothing is persisted.
        let c = crate::account::Candidate::generate();
        assert_ne!(hex_of(&c), old);
        assert_eq!(e.meta(k::IDENTITY_SEED).unwrap().as_deref(), Some(old.as_str()));
        // Parked for a different account, then cancelled (or the app is killed: the parked state is in memory only).
        let c = std::sync::Arc::new(c);
        assert!(matches!(e.gate_account("user-b", PendingSwitch::Tokens { user_id: "user-b".into(), tokens: tok("b"), link: link_of(&c) }), Err(SyncError::AccountSwitchRequired)));
        assert_eq!(e.meta(k::IDENTITY_SEED).unwrap().as_deref(), Some(old.as_str()), "refused: nothing changed");
        rt().block_on(e.cancel_account_switch());
        assert_eq!(e.meta(k::IDENTITY_SEED).unwrap().as_deref(), Some(old.as_str()));
        assert_eq!(convs(&e), 1);
        assert_eq!(e.user_id().as_deref(), Some("user-a"));
    }

    fn hex_of(c: &crate::account::Candidate) -> String { cl_crypto::encoding::hex(&c.id.to_bytes()) }

    #[test]
    fn a_qr_sign_in_for_the_same_account_installs_the_fresh_identity_and_keeps_history() {
        let e = engine(None);
        signed_out_a(&e);
        let old = seed_old_identity(&e);
        let c = std::sync::Arc::new(crate::account::Candidate::generate());
        // The gate passes (same account); the network step after it fails offline, which is fine here.
        let _ = rt().block_on(e.finish_sign_in_with("user-a", tok("a2"), link_of(&c)));
        let now = e.meta(k::IDENTITY_SEED).unwrap().unwrap();
        assert_eq!(now, hex_of(&c));
        assert_ne!(now, old);
        assert_eq!(e.meta(k::REGISTRATION_ID).unwrap().as_deref(), Some(c.bundle.registration_id.to_string().as_str()));
        assert_eq!(e.with_store(|s| repo::prekey_count(s.conn(), "otp")).unwrap() as usize, c.bundle.one_time_prekeys.len());
        assert!(e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().iter().all(|p| p.pub_b64 != "old-spk")), "old prekeys are gone");
        assert_eq!(e.meta(k::DEVICE_ID).unwrap(), None, "the old device row is not reused with the new key");
        assert_eq!(convs(&e), 1, "same account keeps its history");
    }

    #[test]
    fn a_qr_sign_in_for_a_different_account_installs_the_fresh_identity_only_after_the_wipe() {
        let e = engine(None);
        signed_out_a(&e);
        let old = seed_old_identity(&e);
        let c = std::sync::Arc::new(crate::account::Candidate::generate());
        assert!(matches!(e.gate_account("user-b", PendingSwitch::Tokens { user_id: "user-b".into(), tokens: tok("b"), link: link_of(&c) }), Err(SyncError::AccountSwitchRequired)));
        assert_eq!(e.meta(k::IDENTITY_SEED).unwrap().as_deref(), Some(old.as_str()), "before confirm the old identity is live");
        let _ = rt().block_on(e.confirm_account_switch());
        let now = e.meta(k::IDENTITY_SEED).unwrap().unwrap();
        assert_eq!(now, hex_of(&c));
        assert_ne!(now, old, "nothing cryptographic carries from account A to account B");
        assert_eq!(convs(&e), 0);
        assert_eq!(e.user_id(), None, "registration failed (no server here), so nothing of the sign-in stays stored");
        assert_eq!(e.meta(k::DEVICE_ID).unwrap(), None);
        assert!(e.with_store(|s| repo::signed_prekeys(s.conn()).unwrap().iter().all(|p| p.pub_b64 != "old-spk")));
    }

    #[test]
    fn a_kill_after_the_wipe_but_before_the_sign_in_leaves_an_empty_store_that_mints_its_own_identity() {
        let e = engine(None);
        signed_out_a(&e);
        seed_old_identity(&e);
        e.wipe_local().unwrap();
        assert_eq!(e.meta(k::IDENTITY_SEED).unwrap(), None);
        assert_eq!(e.with_store(|s| repo::prekey_count(s.conn(), "spk")).unwrap(), 0);
        assert!(!e.ensure_identity().unwrap().is_empty());
    }

    #[test]
    fn a_2fa_step_for_a_different_account_is_parked_and_resumed_after_the_wipe() {
        let e = engine(None);
        signed_out_a(&e);
        let step = SignInStep::TwoFactorRequired { method: "email".into(), pending_token: "p".into() };
        assert!(matches!(e.gate_account("user-b", PendingSwitch::Step(step.clone())), Err(SyncError::AccountSwitchRequired)));
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        assert_eq!(rt.block_on(e.confirm_account_switch()).unwrap(), step);
        assert_eq!(convs(&e), 0);
    }

    #[test]
    fn signing_up_wipes_only_when_asked_and_refuses_while_signed_in() {
        let e = engine(None);
        signed_out_a(&e);
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(e.wipe_previous_account()).unwrap();
        assert!(e.previous_account().is_none());
        e.persist_session("user-c", tok("c")).unwrap();
        assert!(rt.block_on(e.wipe_previous_account()).is_err());
        assert_eq!(e.user_id().as_deref(), Some("user-c"));
    }

    #[test]
    fn pending_token_user_reads_the_user_id_claim() {
        let p = cl_crypto::encoding::b64_nopad(br#"{"user_id":"u-9","purpose":"login_2fa"}"#).replace('+', "-").replace('/', "_");
        assert_eq!(pending_token_user(&format!("h.{p}.s")).as_deref(), Some("u-9"));
        assert_eq!(pending_token_user("garbage"), None);
    }
}
