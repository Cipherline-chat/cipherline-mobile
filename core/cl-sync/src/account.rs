//! Sign-in, device registration and key maintenance.
use cl_crypto::encoding::{b64, from_hex, hex};
use cl_crypto::identity::{self, KeyBundle};
use cl_crypto::keys;
use cl_net::api::now_ms;
use cl_net::dto::{LoginRequest, LoginResponse, OneTimePrekeyDto, RegisterDeviceRequest, UploadBundleRequest, Verify2faRequest};
use cl_net::TokenPair;
use cl_store::repo::{self, StoredPrekey};
use ed25519_dalek::SigningKey;
use std::sync::atomic::Ordering;

use crate::engine::{keys as k, Engine, SignInStep};
use crate::{Result, SyncError};

/// Event-triggered key checks closer together than this collapse (desktop `PREKEY_CHECK_MIN_SPACING_MS`).
const PREKEY_CHECK_MIN_SPACING_MS: i64 = 60_000;
/// Top up below this many unclaimed one-time prekeys (desktop `CLIENT_OTP_LOW_WATER`).
const CLIENT_OTP_LOW_WATER: u32 = 50;
/// Consumed-OTP messages between drain-driven checks (desktop `OTP_DRAIN_CHECK_EVERY`).
const OTP_DRAIN_CHECK_EVERY: u32 = 10;
/// The server's cap on one upload.
const OTP_UPLOAD_CAP: usize = 200;
const SPK_ROTATE_AFTER_MS: i64 = 25 * 24 * 60 * 60 * 1000;
/// Desktop `SPK_RETENTION_MS`: 30 days (the server's envelope ceiling) + 1 + 1 + 3 days margin.
const SPK_RETENTION_MS: i64 = 35 * 24 * 60 * 60 * 1000;
/// Desktop's status poll.
const KEY_CHECK_PERIOD_SECS: u64 = 15 * 60;
/// The server's own envelope retention (API `UNACKED_ENVELOPE_RETENTION_MS`; desktop `SERVER_ENVELOPE_RETENTION_MS`): an
/// unacked envelope older than this is deleted by the server, and `retired_prekey_ids` lists keys CLAIMED longer ago.
pub const SERVER_ENVELOPE_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// May the server's "this one-time prekey is retired" be believed for a private minted at `created_ms`? (desktop
/// `mayRetireOtp`.) `retired_prekey_ids` is an instruction from an untrusted party to DELETE key material, so it is only
/// acted on when this device's OWN record makes the claim possible: a key claimed more than 30 days ago cannot have been
/// minted less than 30 days ago. Unknown creation time (0) refuses. The check can only ever PREVENT a deletion: keeping a
/// private costs ~100 bytes, deleting one that an in-flight envelope still needs costs a message nothing can decrypt again
/// (the device that is offline for weeks and runs its key check before its envelope drain, or a hostile/buggy server).
pub fn may_retire_otp(created_ms: Option<i64>, now: i64) -> bool {
    created_ms.is_some_and(|c| c > 0 && now - c > SERVER_ENVELOPE_RETENTION_MS)
}

/// A real server lists at most 200 unclaimed and 500 retired ids; anything longer is cut (hostile or buggy server).
const MAX_STATUS_UNCLAIMED: usize = 400;
const MAX_STATUS_RETIRED: usize = 1000;
/// No new prekeys are minted while this many unconsumed privates are already held.
const OTP_LOCAL_MAX: usize = 600;
const ONE_TIME_BATCH: usize = 100;
const OTP_REPUBLISH_DONE: &str = "otp_republish_v1";
/// When a republish last LANDED (ms). A mismatch-triggered republish is honoured at most once per `REPUBLISH_COOLDOWN_MS`:
/// the trigger is attacker-forgeable (any sender can name a held id with a bad wrap), so it must not drive uploads.
pub(crate) const OTP_REPUBLISH_LAST_MS: &str = "otp_republish_last_ms";
pub(crate) const REPUBLISH_COOLDOWN_MS: i64 = 6 * 60 * 60 * 1000;
/// Bumped on EVERY `otp_mismatch`; a republish clears `REPUBLISH_DUE` only if it is unchanged since the plan read it.
pub(crate) const MISMATCH_SEQ: &str = "otp_mismatch_seq";
const OTP_PUBLISHED_MAX: &str = "otp_published_max";
const SPK_PUBLISHED_ID: &str = "spk_published_id";
const SPK_PUBLISHED_MS: &str = "spk_published_ms";
static KEY_CHECK_QUEUED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static OTP_CONSUMED_SINCE_CHECK: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// A QR attempt's own identity key + prekeys. Held in memory ONLY until the person confirms the
/// account (and, for a different account, the wipe): cancelling or killing the app mid-flow leaves
/// the install's existing identity as the live one, and nothing cryptographic carries over from
/// the previous account to the new one.
pub(crate) struct Candidate {
    pub(crate) id: SigningKey,
    pub(crate) bundle: KeyBundle,
}

impl Candidate {
    pub(crate) fn generate() -> Self {
        let id = keys::generate_ed25519();
        let bundle = identity::generate_bundle(&id);
        Candidate { id, bundle }
    }
    pub(crate) fn pub_b64(&self) -> String {
        cl_crypto::encoding::b64(self.id.verifying_key().as_bytes())
    }
}

impl Engine {
    /// Step 1 of sign-in. `identifier` is an email (contains `@`) or a username.
    pub async fn sign_in(&self, identifier: &str, password: &str) -> Result<SignInStep> {
        let id = identifier.trim();
        let req = if id.contains('@') {
            LoginRequest { email: Some(id.to_lowercase()), password: password.into(), device_name: Some(self.cfg.device_name.clone()), ..Default::default() }
        } else {
            LoginRequest { username: Some(id.into()), password: password.into(), device_name: Some(self.cfg.device_name.clone()), ..Default::default() }
        };
        match self.api.login(&req).await? {
            LoginResponse::VerificationRequired { email } => Ok(SignInStep::VerificationRequired { email }),
            LoginResponse::TwoFactorRequired { two_factor_method, pending_2fa_token } => {
                // The pending token names the account: ask about a different one NOW, before a
                // code is typed (the signature is checked by the server when the code is verified).
                let step = SignInStep::TwoFactorRequired { method: two_factor_method.clone(), pending_token: pending_2fa_token.clone() };
                if let Some(uid) = crate::account_switch::pending_token_user(&pending_2fa_token) {
                    self.gate_account(&uid, crate::account_switch::PendingSwitch::Step(step))?;
                }
                Ok(SignInStep::TwoFactorRequired { method: two_factor_method, pending_token: pending_2fa_token })
            }
            LoginResponse::Ok { user_id, access_token, refresh_token } => {
                self.finish_sign_in(&user_id, TokenPair { access: access_token, refresh: refresh_token }).await?;
                Ok(SignInStep::SignedIn)
            }
        }
    }

    pub async fn resend_two_factor_email(&self, pending_token: &str) -> Result<()> {
        self.api.send_2fa_email_code(pending_token).await?;
        Ok(())
    }

    /// Step 2: the 6-digit code (email or authenticator) or a 16-character backup code.
    pub async fn complete_two_factor(&self, pending_token: &str, code: &str, is_backup_code: bool) -> Result<()> {
        let s = self
            .api
            .verify_2fa(&Verify2faRequest {
                pending_2fa_token: pending_token.into(),
                code: code.trim().into(),
                is_backup_code,
                device_name: Some(self.cfg.device_name.clone()),
            })
            .await?;
        self.finish_sign_in(&s.user_id, TokenPair { access: s.access_token, refresh: s.refresh_token }).await
    }

    pub(crate) async fn finish_sign_in(&self, user_id: &str, tokens: TokenPair) -> Result<()> {
        self.finish_sign_in_with(user_id, tokens, None).await
    }

    /// `link`: what a held-back (account switch) sign-in still has to do once confirmed.
    pub(crate) async fn finish_sign_in_with(&self, user_id: &str, tokens: TokenPair, link: Option<crate::account_switch::Resume>) -> Result<()> {
        self.gate_account(user_id, crate::account_switch::PendingSwitch::Tokens { user_id: user_id.into(), tokens: tokens.clone(), link: link.clone() })?;
        // The gate passed (same account, or the wipe already ran): the identity the approver signed
        // for THIS QR attempt becomes the live one. Until here the old identity was untouched.
        if let Some(crate::account_switch::Resume::Link { cand, .. }) = &link {
            self.install_candidate(cand)?;
        }
        // Remember what was stored before: a sign-in that does not finish (the device could not be registered) must leave NOTHING behind,
        // or the next launch finds tokens and calls itself signed in with a device the server has never seen.
        let before: Vec<(&str, Option<String>)> = [k::USER_ID, k::ACCESS, k::REFRESH, crate::device_setup::FRESH_SESSION, crate::history_offer::SIGNED_IN_AT_KEY].into_iter().map(|key| (key, self.meta(key).ok().flatten())).collect();
        self.persist_session(user_id, tokens)?;
        if let Err(e) = self.ensure_device().await {
            self.api.set_tokens(None);
            let s = self.store.lock().unwrap();
            for (key, v) in &before {
                let _ = match v { Some(v) => repo::meta_set(s.conn(), key, v), None => repo::meta_delete(s.conn(), key) };
            }
            return Err(e);
        }
        self.remember_username();
        Ok(())
    }

    /// Save the session for `user_id` (the account gate has already passed).
    pub(crate) fn persist_session(&self, user_id: &str, tokens: TokenPair) -> Result<()> {
        // A fresh session (the same account again, or the new one after a wipe) starts from clean in-memory state.
        self.reset_session_state();
        {
            let s = self.store.lock().unwrap();
            let c = s.conn();
            repo::meta_set(c, k::USER_ID, user_id)?;
            repo::meta_set(c, k::ACCESS, &tokens.access)?;
            repo::meta_set(c, k::REFRESH, &tokens.refresh)?;
            // This install now holds a session it signed in itself: the first-run storage question
            // may ask (device_setup.rs). An install signed in by a build from before that question
            // never gets this mark, so an app update never re-prompts it (usability2 #8).
            repo::meta_set(c, crate::device_setup::FRESH_SESSION, "1")?;
            // The history offer judges "this device has no history" as of NOW, before the first sync stores anything (history_offer.rs).
            repo::meta_set(c, crate::history_offer::SIGNED_IN_AT_KEY, &cl_net::api::now_ms().to_string())?;
        }
        self.api.set_tokens(Some(tokens));
        Ok(())
    }

    /// This device's Ed25519 identity.
    pub(crate) fn identity(&self) -> Result<SigningKey> {
        // The hex seed is the identity's private material: it is wiped when this scope ends.
        let seed = zeroize::Zeroizing::new(self.meta(k::IDENTITY_SEED)?.ok_or_else(|| SyncError::State("no device identity".into()))?);
        let raw = zeroize::Zeroizing::new(from_hex(&seed).map_err(|e| SyncError::Crypto(e.to_string()))?);
        keys::ed25519_signing_key(&raw).map_err(|e| SyncError::Crypto(e.to_string()))
    }

    pub fn identity_pub_b64(&self) -> Result<String> {
        Ok(cl_crypto::encoding::b64(self.identity()?.verifying_key().as_bytes()))
    }

    fn persist_bundle(&self, bundle: &KeyBundle) -> Result<()> {
        let now = now_ms();
        let mut s = self.store.lock().unwrap();
        s.tx(|c| {
            let spk = &bundle.signed_prekey;
            repo::put_prekey(c, "spk", &StoredPrekey { id: spk.id, private: spk.private.clone(), pub_b64: spk.pub_b64.clone(), sig_b64: Some(spk.sig_b64.clone()) }, now)?;
            for o in &bundle.one_time_prekeys {
                repo::put_prekey(c, "otp", &StoredPrekey { id: o.id, private: o.private.clone(), pub_b64: o.pub_b64.clone(), sig_b64: None }, now)?;
            }
            Ok(())
        })?;
        Ok(())
    }

    fn upload_dto(&self, device_id: &str, bundle: &KeyBundle) -> UploadBundleRequest {
        UploadBundleRequest {
            device_id: device_id.into(),
            identity_key_pub_b64: bundle.identity_key_pub_b64.clone(),
            signed_prekey_id: bundle.signed_prekey.id,
            signed_prekey_pub_b64: bundle.signed_prekey.pub_b64.clone(),
            signed_prekey_sig_b64: bundle.signed_prekey.sig_b64.clone(),
            registration_id: bundle.registration_id,
            one_time_prekeys: bundle.one_time_prekeys.iter().map(|p| OneTimePrekeyDto { prekey_id: p.id, prekey_pub_b64: p.pub_b64.clone() }).collect(),
        }
    }

    /// Create this install's identity + key bundle if absent (QR sign-in advertises the key BEFORE
    /// the account is known, so the approver can sign it). Idempotent.
    #[cfg(test)]
    pub(crate) fn ensure_identity(&self) -> Result<String> {
        if self.meta(k::IDENTITY_SEED)?.is_none() {
            let id = keys::generate_ed25519();
            let bundle = identity::generate_bundle(&id);
            self.persist_bundle(&bundle)?;
            let s = self.store.lock().unwrap();
            repo::meta_set(s.conn(), k::REGISTRATION_ID, &bundle.registration_id.to_string())?;
            repo::meta_set(s.conn(), k::IDENTITY_SEED, &hex(&id.to_bytes()))?;
        }
        self.identity_pub_b64()
    }

    /// Persist a QR attempt's candidate identity as THE live identity of this install, replacing
    /// whatever was there (the old device row, seed, registration id and every prekey go first).
    pub(crate) fn install_candidate(&self, cand: &Candidate) -> Result<()> {
        self.forget_device_identity()?;
        self.persist_bundle(&cand.bundle)?;
        let s = self.store.lock().unwrap();
        repo::meta_set(s.conn(), k::REGISTRATION_ID, &cand.bundle.registration_id.to_string())?;
        repo::meta_set(s.conn(), k::IDENTITY_SEED, &hex(&cand.id.to_bytes()))?;
        Ok(())
    }

    /// A fresh identity (first sign-in on this install), proof-of-possession registration, and
    /// the key-bundle upload. Every step is resumable: keys are stored BEFORE any network call,
    /// so a crash never mints an identity that is then lost.
    pub async fn ensure_device(&self) -> Result<()> {
        let user_id = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        self.drop_revoked_device_identity().await;
        let mut fresh_bundle = None;
        if self.meta(k::IDENTITY_SEED)?.is_none() {
            let id = keys::generate_ed25519();
            let bundle = identity::generate_bundle(&id);
            self.persist_bundle(&bundle)?;
            let s = self.store.lock().unwrap();
            repo::meta_set(s.conn(), k::REGISTRATION_ID, &bundle.registration_id.to_string())?;
            repo::meta_set(s.conn(), k::IDENTITY_SEED, &hex(&id.to_bytes()))?;
            fresh_bundle = Some(bundle);
        }
        let identity = self.identity()?;
        let device_id = match self.device_id() {
            Some(d) => d,
            None => {
                let proof = identity::sign_register_proof(&identity, &user_id, now_ms());
                let resp = self
                    .api
                    .register_device(&RegisterDeviceRequest {
                        device_name: self.cfg.device_name.clone(),
                        platform: self.cfg.api.platform.clone(),
                        identity_key_pub_b64: proof.identity_key_pub_b64,
                        identity_proof_sig_b64: proof.proof_sig_b64,
                        proof_ts: proof.proof_ts,
                    })
                    .await?;
                repo::meta_set(self.store.lock().unwrap().conn(), k::DEVICE_ID, &resp.device_id)?;
                self.api.set_device_id(Some(resp.device_id.clone()));
                if resp.requires_pairing {
                    // Device approval is enforced: wait for an approved device (`device_trust.rs`).
                    repo::meta_set(self.store.lock().unwrap().conn(), "device_pending", "1")?;
                }
                resp.device_id
            }
        };
        if self.meta("device_pending")?.as_deref() == Some("1") {
            return Ok(());
        }
        if self.meta(k::BUNDLE_UPLOADED)?.as_deref() != Some("1") {
            let bundle = match fresh_bundle {
                Some(b) => b,
                None => self.bundle_from_store(&identity)?,
            };
            self.api.upload_bundle(&self.upload_dto(&device_id, &bundle)).await?;
            let s = self.store.lock().unwrap();
            repo::meta_set(s.conn(), k::BUNDLE_UPLOADED, "1")?;
            repo::meta_set(s.conn(), k::KEYS_CHECKED_MS, &now_ms().to_string())?;
        }
        Ok(())
    }

    /// A device the account no longer lists (removed from another device, or revoked while this one was signed
    /// out) is dead on the server: nobody encrypts to it and its session never delivers. Signing back in on the
    /// same stored id used to look fine (connected, no errors) while NOTHING arrived (daily-fixes). Forget the
    /// registration and the keys behind it so the sign-in registers a fresh device; history stays. A failed
    /// lookup (offline) changes nothing.
    pub(crate) async fn drop_revoked_device_identity(&self) {
        let Some(mine) = self.device_id() else { return };
        if self.meta("device_pending").ok().flatten().as_deref() == Some("1") { return; } // not listed until approved
        let Ok(list) = self.api.request::<serde_json::Value>(cl_net::reqwest::Method::GET, "/devices", None::<&()>, true).await else { return };
        let Some(arr) = list.as_array() else { return };
        if arr.iter().any(|d| d.get("device_id").and_then(serde_json::Value::as_str) == Some(mine.as_str())) { return; }
        let _ = self.forget_device_identity();
    }

    pub(crate) fn forget_device_identity(&self) -> Result<()> {
        let mut s = self.store.lock().unwrap();
        s.tx(|c| {
            for key in [k::DEVICE_ID, k::BUNDLE_UPLOADED, k::IDENTITY_SEED, k::REGISTRATION_ID, k::KEYS_CHECKED_MS, "device_pending"] {
                repo::meta_delete(c, key)?;
            }
            c.execute_batch("DELETE FROM prekeys")?;
            Ok(())
        })?;
        drop(s);
        self.api.set_device_id(None);
        Ok(())
    }

    /// Rebuild the uploadable bundle (newest SPK + every OTP still held) after a crash.
    fn bundle_from_store(&self, identity: &SigningKey) -> Result<KeyBundle> {
        let s = self.store.lock().unwrap();
        let c = s.conn();
        let spk = repo::signed_prekeys(c)?.into_iter().next().ok_or_else(|| SyncError::State("no signed prekey".into()))?;
        let reg: u32 = repo::meta_get(c, k::REGISTRATION_ID)?.and_then(|v| v.parse().ok()).unwrap_or(1);
        let max = repo::max_prekey_id(c, "otp")?;
        let mut otps = Vec::new();
        for id in 1..=max {
            if let Some(p) = repo::prekey(c, "otp", id)? {
                otps.push(identity::Prekey { id: p.id, private: p.private, pub_b64: p.pub_b64 });
            }
        }
        Ok(KeyBundle {
            identity_key_pub_b64: cl_crypto::encoding::b64(identity.verifying_key().as_bytes()),
            registration_id: reg,
            signed_prekey: identity::SignedPrekey { id: spk.id, private: spk.private, pub_b64: spk.pub_b64, sig_b64: spk.sig_b64.unwrap_or_default() },
            one_time_prekeys: otps,
        })
    }

    /// Keep this device's one-time-prekey pool from running dry (desktop `useKeyRotation` + `prekeyHealth.ts` +
    /// `generateRotationBundle`). Reads `GET /keys/status` and uploads a bundle when the server's pool is below the
    /// CLIENT low-water mark (50, more headroom than the server's own 20) or the signed prekey is due:
    ///  * mints 100 new one-time prekeys only when the pool really is low; rotates the signed prekey only when BOTH
    ///    the server's age and this device's own clock (time of the last PUBLISHED rotation) say 25+ days;
    ///  * carries forward the ids the server still lists as unclaimed AND this device still holds (so a top-up does
    ///    not orphan live prekeys), capped at the server's 200 per upload; never an id that was claimed;
    ///  * forgets a private only when the server lists its id as RETIRED (claimed longer ago than its unacked-envelope
    ///    retention) and NOT as unclaimed; a status without the lists carries and retires nothing. Otherwise a private
    ///    is deleted only by the decrypt that used it;
    ///  * superseded signed-prekey privates are pruned 35 days after supersession (desktop `pruneSupersededSignedPrekeys`).
    ///
    /// **Single flight.** One check runs at a time (`keys_gate`); a trigger that finds one running returns at once
    /// (it is coalesced into it). Everything that allocates ids and stores private keys happens in ONE transaction
    /// under the store lock with no `await`, BEFORE the upload, so the keys uploaded are exactly the keys stored (two
    /// runs minting the same ids with different keys used to be possible). Event-triggered checks are spaced 60 s apart
    /// (decided inside the gate); `force` skips the spacing. Returns whether a bundle was uploaded.
    pub async fn maintain_keys(&self, force: bool) -> Result<bool> {
        let Ok(_gate) = self.keys_gate.try_lock() else { return Ok(false) };
        let now = now_ms();
        let last: i64 = self.meta(k::KEYS_CHECKED_MS)?.and_then(|v| v.parse().ok()).unwrap_or(0);
        if !force && now - last < PREKEY_CHECK_MIN_SPACING_MS {
            return Ok(false);
        }
        let device_id = self.device_id().ok_or_else(|| SyncError::State("no device".into()))?;
        repo::meta_set(self.store.lock().unwrap().conn(), k::KEYS_CHECKED_MS, &now.to_string())?;
        self.prune_superseded_signed_prekeys(now)?;
        let held_from = {
            let s = self.store.lock().unwrap();
            s.conn().query_row("SELECT COALESCE(MIN(id), 0) FROM prekeys WHERE kind = 'otp'", [], |r| r.get::<_, u32>(0)).unwrap_or(0)
        };
        let status = self.api.key_status(&device_id, Some(held_from)).await?;
        let Some(plan) = self.plan_key_upload(&status, now)? else { return Ok(false) };
        let identity = self.identity()?;
        let reg = self.meta(k::REGISTRATION_ID)?.and_then(|v| v.parse().ok()).unwrap_or(1);
        // Stored (durably) before it is published; the same keys are what is uploaded.
        let Some(prepared) = self.prepare_upload(&identity, reg, &plan, now)? else { return Ok(false) };
        self.api.upload_bundle(&self.upload_dto(&device_id, &prepared.bundle)).await?;
        self.mark_published(&prepared, now_ms())?;
        Ok(true)
    }

    /// Decide what a status calls for (pure of the network; `now` injected for tests).
    pub(crate) fn plan_key_upload(&self, status: &cl_net::dto::KeyStatus, now: i64) -> Result<Option<KeyUploadPlan>> {
        let pool_low = status.otp_remaining < CLIENT_OTP_LOW_WATER;
        // The rotation clock starts when a rotation was PUBLISHED (a failed upload must not push the next try out by 25 days);
        // before any rotation, the time the newest signed prekey was created (registration).
        let published_ms: i64 = match self.meta(SPK_PUBLISHED_MS)?.and_then(|v| v.parse().ok()) {
            Some(v) => v,
            None => {
                // Only signed prekeys that were published count (a rotation stored but not uploaded must not restart the clock).
                let upto: u32 = self.meta(SPK_PUBLISHED_ID)?.and_then(|v| v.parse().ok()).unwrap_or(u32::MAX);
                let s = self.store.lock().unwrap();
                s.conn().query_row("SELECT COALESCE(MAX(created_ms), 0) FROM prekeys WHERE kind = 'spk' AND id <= ?1", [upto], |r| r.get(0)).unwrap_or(0)
            }
        };
        let rotate_spk = status.spk_age_days >= 25.0 && published_ms > 0 && now - published_ms >= SPK_ROTATE_AFTER_MS;
        // A republish re-offers every still-unclaimed prekey we hold under its STORED public key. It repairs a server pool whose
        // public keys are not the stored ones (an envelope proved it: `otp_republish_due`), and runs once per install of this
        // version in case an earlier build ever left such a pool (`otp_republish_v1`).
        let republish = self.meta(crate::decrypt_diag::REPUBLISH_DUE)?.as_deref() == Some("1") || self.meta(OTP_REPUBLISH_DONE)?.is_none();
        if !pool_low && !rotate_spk && !republish {
            return Ok(None);
        }
        // Server-supplied lists are untrusted input: bounded (a real server sends at most 200 unclaimed and 500 retired).
        let mismatch_seq: u64 = self.meta(MISMATCH_SEQ)?.and_then(|v| v.parse().ok()).unwrap_or(0);
        let cap = |v: &Option<Vec<u32>>, n: usize| v.as_ref().map(|l| l.iter().copied().take(n).collect::<Vec<u32>>()).unwrap_or_default();
        Ok(Some(KeyUploadPlan {
            mint: pool_low,
            rotate_spk,
            republish,
            mismatch_seq,
            unclaimed: cap(&status.unclaimed_prekey_ids, MAX_STATUS_UNCLAIMED),
            retired: cap(&status.retired_prekey_ids, MAX_STATUS_RETIRED),
        }))
    }

    /// Allocate ids, create keys, STORE the privates and forget the retired ids: one transaction under the store lock,
    /// no await. Returns the bundle to upload, or None when nothing can be uploaded (the server claims a pool that
    /// local state contradicts: more than `OTP_LOCAL_MAX` unconsumed privates are already held).
    pub(crate) fn prepare_upload(&self, identity: &SigningKey, reg: u32, plan: &KeyUploadPlan, now: i64) -> Result<Option<PreparedUpload>> {
        use std::collections::{HashMap, HashSet};
        let mut s = self.store.lock().unwrap();
        let mut out: Option<PreparedUpload> = None;
        s.tx(|c| {
            // One query for every held one-time prekey (id, private, public); the plan's lists are then set lookups.
            let mut held: HashMap<u32, (zeroize::Zeroizing<[u8; 32]>, String)> = HashMap::new();
            for id in repo::otp_ids(c)? {
                if let Some(p) = repo::prekey(c, "otp", id)? {
                    // Never upload an unverified stored public (C3): it is re-derived from the private every time. A row whose
                    // stored public does not belong to its private (corruption, an old bug) is repaired in place, so what the
                    // server hands senders is always a key this device can open.
                    let derived = keys::x25519_public_b64(&p.private);
                    if derived != p.pub_b64 {
                        c.execute("UPDATE prekeys SET pub_b64 = ?2 WHERE kind = 'otp' AND id = ?1", cl_store::rusqlite::params![id, derived])?;
                    }
                    held.insert(id, (p.private, derived));
                }
            }
            // First time: everything held so far was published (registration / an earlier version). Recorded BEFORE anything is
            // minted, so a failed attempt's unpublished privates are never mistaken for published ones.
            let published_max: u32 = match repo::meta_get(c, OTP_PUBLISHED_MAX)?.and_then(|v| v.parse().ok()) {
                Some(v) => v,
                None => { let m = held.keys().copied().max().unwrap_or(0); repo::meta_set(c, OTP_PUBLISHED_MAX, &m.to_string())?; m }
            };
            let unclaimed: HashSet<u32> = plan.unclaimed.iter().copied().collect();
            // Retire only what the server says is safe, never an id it ALSO lists as unclaimed (a contradiction resolves to "keep"),
            // and never a private WE minted less than the server's envelope-retention window ago (`may_retire_otp`).
            let created = repo::otp_created_ms(c)?;
            let retire: Vec<u32> = plan.retired.iter().copied()
                .filter(|id| !unclaimed.contains(id) && held.contains_key(id) && may_retire_otp(created.get(id).copied(), now))
                .collect();
            let retire_set: HashSet<u32> = retire.iter().copied().collect();
            // Carry: published, still unclaimed on the server, still held here, not being retired.
            let mut carried: Vec<identity::Prekey> = unclaimed.iter().copied()
                .filter(|id| *id <= published_max && !retire_set.contains(id))
                .filter_map(|id| held.get(&id).map(|(pk, pubk)| identity::Prekey { id, private: pk.clone(), pub_b64: pubk.clone() }))
                .collect();
            carried.sort_by_key(|p| p.id);
            // A republish re-offers what the server still lists; it never mints (only a low pool does). With nothing to re-offer
            // (a status without the id lists, or a server that lists none) there is nothing to repair: settle it without an
            // upload, and carry on only for a reason that stands on its own (a low pool, a due signed-prekey rotation).
            let republish = plan.republish && (plan.mint || !carried.is_empty());
            if plan.republish && !republish {
                settle_republish(c, plan.mismatch_seq, now)?;
                if !plan.mint && !plan.rotate_spk { return Ok(()); }
            }
            // Privates minted by an EARLIER attempt whose upload failed (id above the last published one) are re-offered as they
            // are, never replaced by new ones: a retry does not grow the store, and a lost response cannot orphan a published key.
            let mut batch: Vec<identity::Prekey> = held.iter().filter(|(id, _)| **id > published_max)
                .map(|(id, (pk, pubk))| identity::Prekey { id: *id, private: pk.clone(), pub_b64: pubk.clone() }).collect();
            batch.sort_by_key(|p| p.id);
            batch.truncate(ONE_TIME_BATCH);
            let want_batch = plan.mint || (carried.is_empty() && !republish);
            if want_batch {
                let can_mint = held.len() <= OTP_LOCAL_MAX; // the server claims a pool we plainly hold: no unbounded minting
                if !can_mint && batch.is_empty() && carried.is_empty() { return Ok(()); }
                let mut next = repo::max_prekey_id(c, "otp")?;
                while can_mint && batch.len() < ONE_TIME_BATCH {
                    next += 1;
                    let (private, pub_b64) = keys::generate_x25519();
                    batch.push(identity::Prekey { id: next, private, pub_b64 });
                }
            } else {
                batch.clear();
            }
            // The server caps an upload at 200: keep every fresh key, trim the oldest carried ones.
            let room = OTP_UPLOAD_CAP.saturating_sub(batch.len());
            if carried.len() > room { let drop = carried.len() - room; carried.drain(..drop); }
            let signed_prekey = if plan.rotate_spk {
                let spk_published: u32 = match repo::meta_get(c, SPK_PUBLISHED_ID)?.and_then(|v| v.parse().ok()) {
                    Some(v) => v,
                    None => { let m = repo::max_prekey_id(c, "spk")?; repo::meta_set(c, SPK_PUBLISHED_ID, &m.to_string())?; m }
                };
                // An unpublished signed prekey from a failed attempt is reused rather than minting another.
                match repo::signed_prekeys(c)?.into_iter().find(|p| p.id > spk_published) {
                    Some(p) => identity::SignedPrekey { id: p.id, private: p.private, pub_b64: p.pub_b64, sig_b64: p.sig_b64.unwrap_or_default() },
                    None => identity::rotation_bundle(identity, reg, repo::max_prekey_id(c, "spk")?, 0).signed_prekey,
                }
            } else {
                let spk = repo::signed_prekeys(c)?.into_iter().next().ok_or_else(|| cl_store::StoreError::Invalid("no signed prekey".into()))?;
                identity::SignedPrekey { id: spk.id, private: spk.private, pub_b64: spk.pub_b64, sig_b64: spk.sig_b64.unwrap_or_default() }
            };
            // Persist: new privates and the new signed prekey (a mismatch with a stored key is an error, never a silent skip).
            if plan.rotate_spk {
                match repo::prekey(c, "spk", signed_prekey.id)? {
                    Some(have) if have.pub_b64 != signed_prekey.pub_b64 => return Err(cl_store::StoreError::Invalid("signed prekey id collision".into())),
                    Some(_) => {}
                    None => repo::put_prekey(c, "spk", &StoredPrekey { id: signed_prekey.id, private: signed_prekey.private.clone(), pub_b64: signed_prekey.pub_b64.clone(), sig_b64: Some(signed_prekey.sig_b64.clone()) }, now)?,
                }
            }
            for o in batch.iter() {
                match repo::prekey(c, "otp", o.id)? {
                    Some(have) if have.pub_b64 != o.pub_b64 => return Err(cl_store::StoreError::Invalid("one-time prekey id collision".into())),
                    Some(_) => {}
                    None => repo::put_prekey(c, "otp", &StoredPrekey { id: o.id, private: o.private.clone(), pub_b64: o.pub_b64.clone(), sig_b64: None }, now)?,
                }
            }
            for id in &retire { repo::delete_prekey(c, "otp", *id)?; }
            let top = batch.iter().map(|p| p.id).max();
            let mut otps = carried;
            otps.extend(batch);
            out = Some(PreparedUpload {
                bundle: KeyBundle { identity_key_pub_b64: b64(identity.verifying_key().as_bytes()), registration_id: reg, signed_prekey, one_time_prekeys: otps },
                rotated: plan.rotate_spk,
                republished: republish,
                mismatch_seq: plan.mismatch_seq,
                top_new_id: top,
            });
            Ok(())
        })?;
        Ok(out)
    }

    /// The upload succeeded: remember what is published (the ids and the signed prekey), start the rotation clock,
    /// and stamp the superseded signed prekeys so they can be pruned.
    pub(crate) fn mark_published(&self, p: &PreparedUpload, now: i64) -> Result<()> {
        let mut s = self.store.lock().unwrap();
        s.tx(|c| {
            if let Some(top) = p.top_new_id {
                let cur: u32 = repo::meta_get(c, OTP_PUBLISHED_MAX)?.and_then(|v| v.parse().ok()).unwrap_or(0);
                repo::meta_set(c, OTP_PUBLISHED_MAX, &cur.max(top).to_string())?;
            }
            if p.republished { settle_republish(c, p.mismatch_seq, now)?; }
            if p.rotated {
                repo::meta_set(c, SPK_PUBLISHED_ID, &p.bundle.signed_prekey.id.to_string())?;
                repo::meta_set(c, SPK_PUBLISHED_MS, &now.to_string())?;
            }
            Ok(())
        })?;
        drop(s);
        if p.rotated { self.prune_superseded_signed_prekeys(now)?; }
        Ok(())
    }

    /// Desktop `pruneSupersededSignedPrekeys`: a signed-prekey private is deleted 35 days after it was SUPERSEDED. The active
    /// (newest) one is never deleted; a superseded key without a stamp is stamped, not deleted (starts its clock); a stamp in
    /// the future is re-stamped; with no signed prekey at all nothing is done. Returns the ids deleted.
    pub(crate) fn prune_superseded_signed_prekeys(&self, now: i64) -> Result<Vec<u32>> {
        let mut s = self.store.lock().unwrap();
        let mut deleted = Vec::new();
        s.tx(|c| {
            let all = repo::signed_prekeys(c)?; // newest first
            let Some(newest) = all.first().map(|p| p.id) else { return Ok(()) };
            // The active key is the one the server is serving: the last PUBLISHED one. A newer stored key whose upload failed
            // is not yet active, but it is never a candidate for deletion either.
            let active = repo::meta_get(c, SPK_PUBLISHED_ID)?.and_then(|v| v.parse::<u32>().ok()).unwrap_or(newest);
            for p in &all {
                let key = format!("spk_superseded:{}", p.id);
                if p.id >= active { repo::meta_delete(c, &key)?; continue; }
                let stamp: Option<i64> = repo::meta_get(c, &key)?.and_then(|v| v.parse().ok());
                match stamp {
                    None => repo::meta_set(c, &key, &now.to_string())?,
                    Some(t) if t > now => repo::meta_set(c, &key, &now.to_string())?,
                    Some(t) if now - t > SPK_RETENTION_MS => {
                        repo::delete_prekey(c, "spk", p.id)?;
                        repo::meta_delete(c, &key)?;
                        deleted.push(p.id);
                    }
                    Some(_) => {}
                }
            }
            Ok(())
        })?;
        Ok(deleted)
    }

    /// Every 15 minutes while the engine runs (desktop `useKeyRotation`'s poll), so a pool drained within the server's
    /// claim budget is refilled even when no message arrives and the socket never reconnects.
    pub(crate) fn spawn_key_check_timer(&self) {
        let me = self.me.clone();
        let (_, alive) = self.timer_generation("key_check");
        let addr = self as *const Engine as usize;
        tokio::spawn(async move {
            let _loop = crate::key_rotation::LoopGuard::new(addr);
            while alive() {
                tokio::time::sleep(crate::key_rotation::timer_period(addr, KEY_CHECK_PERIOD_SECS)).await;
                if !alive() { break; }
                let Some(e) = me.upgrade() else { break };
                if e.is_signed_in() && e.sweep_allowed() { let _ = e.maintain_keys(false).await; }
            }
        });
    }

    /// Feed one inbound DM's decrypt result (desktop `notePrekeyUsage`): one that used NO one-time prekey of ours means
    /// our pool was empty (or withheld) when it was sent, so check now; every 10th that did, check too (the pool is
    /// draining). Local only. At most one check task is queued at a time however many envelopes a page holds.
    pub(crate) fn note_prekey_usage(&self, used_otp: bool) {
        let trigger = if used_otp {
            OTP_CONSUMED_SINCE_CHECK.fetch_add(1, Ordering::Relaxed) + 1 >= OTP_DRAIN_CHECK_EVERY
        } else {
            true
        };
        if !trigger { return; }
        OTP_CONSUMED_SINCE_CHECK.store(0, Ordering::Relaxed);
        self.spawn_key_check();
    }

    /// Queue ONE key check (however many callers ask while one is queued or running).
    pub(crate) fn spawn_key_check(&self) {
        if tokio::runtime::Handle::try_current().is_ok() && self.is_signed_in()
            && KEY_CHECK_QUEUED.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok() {
            let e = self.arc();
            tokio::spawn(async move {
                let _ = e.maintain_keys(false).await;
                KEY_CHECK_QUEUED.store(false, Ordering::Release);
            });
        }
    }
}

/// A republish is over (it landed, or there was nothing to re-offer): the once-per-install latch is set, the cool-down clock
/// starts, and `REPUBLISH_DUE` is cleared ONLY if no mismatch arrived since the plan read `seq` (otherwise the newer repair
/// signal survives and the next key check acts on it, subject to the cool-down).
fn settle_republish(c: &cl_store::rusqlite::Connection, seq: u64, now: i64) -> cl_store::Result<()> {
    repo::meta_set(c, OTP_REPUBLISH_DONE, "1")?;
    repo::meta_set(c, OTP_REPUBLISH_LAST_MS, &now.to_string())?;
    let current: u64 = repo::meta_get(c, MISMATCH_SEQ)?.and_then(|v| v.parse().ok()).unwrap_or(0);
    if current == seq { repo::meta_set(c, crate::decrypt_diag::REPUBLISH_DUE, "0")?; }
    Ok(())
}

/// What a key-status calls for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyUploadPlan {
    pub mint: bool,
    pub rotate_spk: bool,
    pub republish: bool,
    /// `MISMATCH_SEQ` as the plan read it.
    pub mismatch_seq: u64,
    pub unclaimed: Vec<u32>,
    pub retired: Vec<u32>,
}

/// A bundle whose privates are already stored.
pub(crate) struct PreparedUpload {
    pub bundle: KeyBundle,
    pub rotated: bool,
    pub republished: bool,
    pub mismatch_seq: u64,
    /// Highest id among the one-time prekeys that were new or re-offered unpublished ones.
    pub top_new_id: Option<u32>,
}

#[cfg(test)]
mod revoked_device_tests {
    use super::*;
    use crate::engine::EngineConfig;

    #[test]
    fn forgetting_a_revoked_device_keeps_history_but_not_its_identity() {
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [4; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        e.ensure_identity().unwrap();
        e.with_store(|s| {
            repo::meta_set(s.conn(), k::DEVICE_ID, "dead-device").unwrap();
            repo::meta_set(s.conn(), k::USER_ID, "u").unwrap();
            repo::meta_set(s.conn(), k::BUNDLE_UPLOADED, "1").unwrap();
            repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: None, created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap();
        });
        assert!(e.with_store(|s| repo::prekey_count(s.conn(), "spk")).unwrap() > 0);
        e.forget_device_identity().unwrap();
        e.with_store(|s| {
            let c = s.conn();
            for key in [k::DEVICE_ID, k::IDENTITY_SEED, k::BUNDLE_UPLOADED] { assert_eq!(repo::meta_get(c, key).unwrap(), None, "{key}"); }
            assert_eq!(repo::prekey_count(c, "spk").unwrap(), 0);
            assert_eq!(repo::prekey_count(c, "otp").unwrap(), 0);
            assert_eq!(repo::meta_get(c, k::USER_ID).unwrap().as_deref(), Some("u"));
            assert_eq!(repo::conversations(c).unwrap().len(), 1, "history stays");
        });
        // The next sign-in mints a fresh identity.
        let before = e.ensure_identity().unwrap();
        assert!(!before.is_empty());
    }
}

#[cfg(test)]
mod failed_registration_tests {
    use super::*;
    use crate::engine::EngineConfig;

    #[tokio::test]
    async fn a_sign_in_whose_device_cannot_register_leaves_nothing_stored() {
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [5; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        let r = e.finish_sign_in_with("user-a", TokenPair { access: "a".into(), refresh: "r".into() }, None).await;
        assert!(r.is_err(), "the server is unreachable, so the device cannot be registered");
        assert!(e.api.tokens().is_none(), "no live session in memory");
        for key in [k::ACCESS, k::REFRESH, k::USER_ID, crate::device_setup::FRESH_SESSION, crate::history_offer::SIGNED_IN_AT_KEY] {
            assert_eq!(e.meta(key).unwrap(), None, "{key} must not survive a failed sign-in (the next launch would be 'signed in' with an unregistered device)");
        }
        // and the same call from a phone that already held this account keeps what it had
        e.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, "user-a").unwrap(); });
        assert!(e.finish_sign_in_with("user-a", TokenPair { access: "a2".into(), refresh: "r2".into() }, None).await.is_err());
        assert_eq!(e.meta(k::USER_ID).unwrap().as_deref(), Some("user-a"));
        assert_eq!(e.meta(k::ACCESS).unwrap(), None);
    }
}
