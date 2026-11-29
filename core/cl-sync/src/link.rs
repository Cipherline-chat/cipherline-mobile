//! QR sign-in / device linking (desktop `qrSignInController`, `phoneLinkController`; server
//! `apps/api/src/link`). Both halves live here:
//!
//! * NEW device (signed out): show a QR ([`Engine::link_begin_show_qr`]) or scan a signed-in
//!   device's invite ([`Engine::link_join_invite`]); poll; open the sealed grant; redeem the claim
//!   secret; NAME THE ACCOUNT and wait for the person to confirm before anything is persisted.
//! * APPROVER (signed in): scan a new device's QR ([`Engine::link_scan`]), type the six digits it
//!   shows, approve (signed by this device's identity key), seal the grant, post it.
//!
//! The grant crypto is `cl_crypto::link` (byte-compatible with desktop, oracle-tested).
use std::collections::HashMap;
use std::sync::Mutex;

use cl_crypto::link as lk;
use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_net::TokenPair;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::engine::Engine;
use crate::{Result, SyncError};

fn st(m: &str) -> SyncError { SyncError::State(m.into()) }
fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(Value::as_str).map(str::to_owned) }

/// What the new device is showing / has done so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownLink {
    pub link_id: String,
    /// The QR text to render (forward flow only; render it LOCALLY).
    pub qr_text: Option<String>,
    pub fingerprint: String,
    /// Invite flow: the six digits to show right away.
    pub code: Option<String>,
    pub expires_in_s: u32,
    pub via_invite: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfirmIdentity {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub approved_by_device_name: String,
}

/// `phase`: waiting | scanned | approving | opening | confirm | denied | expired | error
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkProgress {
    pub phase: String,
    /// The six digits the approver must type (shown only from `scanned`, or at once for an invite).
    pub code: Option<String>,
    pub identity: Option<ConfirmIdentity>,
    pub message: Option<String>,
    pub locked: bool,
    pub expires_in_s: u32,
}

/// A freshly opened near session: its id, the ephemeral X25519 pair (the grant is sealed to the same key) and the TTL.
/// `relay_token` (F5): 32 random bytes that only this device holds (memory only; never in the QR, never in the typed code). The server was
/// given SHA-256 of it at create / join; every relay POST as side `n` proves knowledge of it, so somebody who merely saw the QR cannot post as `n`.
/// `identity_pub` (F4): this device's identity public key, sealed into the `hello_ack` so the approver can check it against the server's scan answer.
pub(crate) struct NearNew { pub link_id: String, pub ek_priv: Zeroizing<[u8; 32]>, pub en_pub: [u8; 32], pub ttl_s: u32, pub relay_token: Zeroizing<[u8; 32]>, pub identity_pub: [u8; 32] }

/// A fresh relay token and the `relay_auth_b64` the server stores for it: standard base64 (padded) of SHA-256(token).
fn new_relay_token() -> (Zeroizing<[u8; 32]>, String) {
    use sha2::{Digest, Sha256};
    let mut t = Zeroizing::new([0u8; 32]);
    rand_core::RngCore::fill_bytes(&mut rand_core::OsRng, t.as_mut());
    let auth = cl_crypto::encoding::b64(&Sha256::digest(t.as_ref()));
    (t, auth)
}

fn prog(phase: &str) -> LinkProgress { LinkProgress { phase: phase.into(), ..Default::default() } }

struct PendingSignIn { user_id: String, access: String, refresh: String, device_name: String, username: String, discriminator: Option<u32> }

struct NewSession {
    cand: std::sync::Arc<crate::account::Candidate>,
    link_id: String,
    ek_priv: Zeroizing<[u8; 32]>,
    ek_pub_b64: String,
    code: String,
    via_invite: bool,
    opening: bool,
    pending: Option<PendingSignIn>,
    /// Tokens minted by the claim, kept so a connection drop AFTER the (single-use) claim resumes at "who is this" instead of failing 409.
    claimed: Option<(String, String, String, String)>,
    terminal: Option<LinkProgress>,
}

static NEW: Mutex<Option<NewSession>> = Mutex::new(None);

/// A new-device session set aside by [`Engine::link_take_new`].
pub(crate) struct StashedNew(NewSession);

struct ApproverCtx { ek_pub_b64: String, identity_key: Option<String>, v: u8 }
static APPROVER: Mutex<Option<HashMap<String, ApproverCtx>>> = Mutex::new(None);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApproverPreview {
    pub link_id: String,
    pub device_label: String,
    pub platform: Option<String>,
    pub fingerprint: String,
    pub requires_code: bool,
    pub requires_2fa: bool,
    pub expires_in_s: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApproveOutcome {
    Done,
    /// A 4xx the person can act on: `code` is the server's machine code (`link_code_mismatch`,
    /// `link_2fa_required`, `link_2fa_invalid`, `link_locked`, ...).
    Rejected { code: Option<String>, message: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InviteShown { pub invite_id: String, pub qr_text: String, pub expires_in_s: u32 }

/// Poll result of the owner's invite: `open | joined | approving | granted | claimed | denied | expired`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InviteProgress {
    pub state: String,
    pub device_label: Option<String>,
    pub platform: Option<String>,
    pub requires_2fa: bool,
    pub locked: bool,
    pub expires_in_s: u32,
}

fn is_hostile_id(id: &str) -> bool {
    id.len() != 22 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Engine {
    fn clear_new(&self) { *NEW.lock().unwrap() = None; }

    // ── NEW device: show a QR ────────────────────────────────────────────────

    /// "Sign in with a QR code": mint an ephemeral key + six-digit code, open the session
    /// (advertising this install's identity key so the approver can sign it), return the QR.
    pub async fn link_begin_show_qr(&self) -> Result<ShownLink> {
        self.clear_new();
        let cand = std::sync::Arc::new(crate::account::Candidate::generate());
        let identity_pub = cand.pub_b64();
        let (priv_raw, pub_b64) = lk::new_link_keypair();
        let code = lk::generate_verification_code();
        let body = json!({
            "ek_pub_b64": pub_b64, "device_label": self.cfg.device_name, "code": code,
            "platform": self.cfg.api.platform, "identity_key_pub_b64": identity_pub,
        });
        let r: Value = self.api.request(Method::POST, "/link/sessions", Some(&body), false).await?;
        let link_id = s(&r, "link_id").ok_or_else(|| st("The server's answer was incomplete."))?;
        if is_hostile_id(&link_id) { return Err(st("Sign-in code was malformed. Please try again.")); }
        let fp = lk::link_fingerprint(&pub_b64).map_err(|e| SyncError::Crypto(e.to_string()))?;
        let ttl = r.get("ttl_s").and_then(Value::as_u64).unwrap_or(120) as u32;
        let qr = lk::build_link_qr(&link_id, &pub_b64);
        *NEW.lock().unwrap() = Some(NewSession { cand, link_id: link_id.clone(), ek_priv: priv_raw, ek_pub_b64: pub_b64, code, via_invite: false, opening: false, pending: None, claimed: None, terminal: None });
        Ok(ShownLink { link_id, qr_text: Some(qr), fingerprint: fp, code: None, expires_in_s: ttl, via_invite: false })
    }

    // ── NEW device, proximity sign-in (`near.rs`): the same session state, opened as a NEAR session ───────────────
    // A near session has no six-digit code (the proximity proof the approver verifies and signs stands in for it) and the
    // identity key is mandatory (the v2 approval signs it). Everything after the grant (poll, open, claim, who-is-this,
    // confirm, cancel) is exactly the classic path above, so there is ONE place that persists a sign-in.

    /// Open a near session (`near: true`, optionally with the typed-code hash for the no-camera pairing). The caller shows
    /// the code built from the returned keys and runs the proximity exchange.
    pub(crate) async fn link_begin_near(&self, near_code_hash: Option<String>) -> Result<NearNew> {
        self.clear_new();
        let cand = std::sync::Arc::new(crate::account::Candidate::generate());
        let (priv_raw, pub_b64) = lk::new_link_keypair();
        let (relay_token, relay_auth_b64) = new_relay_token();
        let mut body = json!({
            "ek_pub_b64": pub_b64, "device_label": self.cfg.device_name, "platform": self.cfg.api.platform,
            "identity_key_pub_b64": cand.pub_b64(), "near": true, "relay_auth_b64": relay_auth_b64,
        });
        if let Some(h) = near_code_hash { body["near_code_hash"] = h.into(); }
        let r: Value = self.api.request(Method::POST, "/link/sessions", Some(&body), false).await?;
        let link_id = s(&r, "link_id").ok_or_else(|| st("The server's answer was incomplete."))?;
        if is_hostile_id(&link_id) { return Err(st("Sign-in code was malformed. Please try again.")); }
        let ttl = r.get("ttl_s").and_then(Value::as_u64).unwrap_or(120) as u32;
        self.install_near_new(cand, link_id, priv_raw, pub_b64, false, ttl, relay_token)
    }

    /// Reverse flow: join the invite a signed-in device is showing, as a near session.
    pub(crate) async fn link_join_near_invite(&self, invite_id: &str) -> Result<NearNew> {
        if is_hostile_id(invite_id) { return Err(st("That isn't a Cipherline sign-in code.")); }
        self.clear_new();
        let cand = std::sync::Arc::new(crate::account::Candidate::generate());
        let (priv_raw, pub_b64) = lk::new_link_keypair();
        let (relay_token, relay_auth_b64) = new_relay_token();
        let ttl = crate::near::http::join_near(&self.api, invite_id, &pub_b64, &cand.pub_b64(), &self.cfg.device_name, &self.cfg.api.platform, &relay_auth_b64).await?;
        self.install_near_new(cand, invite_id.to_owned(), priv_raw, pub_b64, true, ttl, relay_token)
    }

    /// Take the current new-device session out of the slot WITHOUT cancelling it (its relay and server session stay valid), so a second
    /// session can be opened beside it (contract 11.1: the previous typed code keeps resolving until it expires).
    pub(crate) fn link_take_new(&self) -> Option<StashedNew> { NEW.lock().unwrap().take().map(StashedNew) }

    /// Put a stashed session back as THE current one (it was scanned after a newer one was opened).
    pub(crate) fn link_restore_new(&self, s: StashedNew) { *NEW.lock().unwrap() = Some(s.0); }

    #[allow(clippy::too_many_arguments)]
    fn install_near_new(&self, cand: std::sync::Arc<crate::account::Candidate>, link_id: String, ek_priv: Zeroizing<[u8; 32]>, ek_pub_b64: String, via_invite: bool, ttl_s: u32, relay_token: Zeroizing<[u8; 32]>) -> Result<NearNew> {
        let en_pub: [u8; 32] = cl_crypto::encoding::from_b64(&ek_pub_b64).ok().and_then(|v| v.try_into().ok()).ok_or_else(|| st("The ephemeral key was malformed."))?;
        let identity_pub: [u8; 32] = cl_crypto::encoding::from_b64(&cand.pub_b64()).ok().and_then(|v| v.try_into().ok()).ok_or_else(|| st("The identity key was malformed."))?;
        let keep = Zeroizing::new(*ek_priv);
        *NEW.lock().unwrap() = Some(NewSession { cand, link_id: link_id.clone(), ek_priv, ek_pub_b64, code: String::new(), via_invite, opening: false, pending: None, claimed: None, terminal: None });
        Ok(NearNew { link_id, ek_priv: keep, en_pub, ttl_s, relay_token, identity_pub })
    }

    /// "Scan a code from your computer": join a signed-in device's invite; the six digits go on
    /// screen at once for the owner to type.
    pub async fn link_join_invite(&self, qr_text: &str) -> Result<ShownLink> {
        let invite_id = match lk::parse_link_qr(qr_text) {
            Some(lk::LinkQr::Invite { invite_id }) => invite_id,
            // A computer's own "Sign in with your phone" code is shown by a device that is signing IN: it is
            // approved from a phone that is already signed in, not scanned by one that is signed out.
            Some(lk::LinkQr::Link { .. }) => return Err(st("That code is for signing a computer in from a phone that is already signed in. On your computer open Settings → Devices → Sign in on your phone, and scan that code instead.")),
            _ => return Err(st("That isn't a Cipherline sign-in code.")),
        };
        self.clear_new();
        let cand = std::sync::Arc::new(crate::account::Candidate::generate());
        let identity_pub = cand.pub_b64();
        let (priv_raw, pub_b64) = lk::new_link_keypair();
        let code = lk::generate_verification_code();
        let body = json!({
            "ek_pub_b64": pub_b64, "device_label": self.cfg.device_name, "platform": self.cfg.api.platform,
            "code": code, "identity_key_pub_b64": identity_pub,
        });
        let r: Value = self.api.request(Method::POST, &format!("/link/invites/{invite_id}/join"), Some(&body), false).await.map_err(|e| match e {
            cl_net::NetError::Api { status: 404, .. } => st("That code has expired. On your computer choose Show a code again, then scan the new one."),
            other => SyncError::from(other),
        })?;
        let ttl = r.get("ttl_s").and_then(Value::as_u64).unwrap_or(120) as u32;
        let fp = lk::link_fingerprint(&pub_b64).map_err(|e| SyncError::Crypto(e.to_string()))?;
        *NEW.lock().unwrap() = Some(NewSession { cand, link_id: invite_id.clone(), ek_priv: priv_raw, ek_pub_b64: pub_b64, code: code.clone(), via_invite: true, opening: false, pending: None, claimed: None, terminal: None });
        Ok(ShownLink { link_id: invite_id, qr_text: None, fingerprint: fp, code: Some(code), expires_in_s: ttl, via_invite: true })
    }

    /// One poll tick (call every ~2 s). On `granted` this opens the grant, redeems the claim and
    /// resolves the AUTHORITATIVE account for the new token, returning `confirm`.
    pub async fn link_poll(&self) -> Result<LinkProgress> {
        let (link_id, code, via_invite) = {
            let g = NEW.lock().unwrap();
            let Some(n) = g.as_ref() else { return Err(st("No sign-in is in progress.")) };
            if let Some(t) = &n.terminal { return Ok(t.clone()); }
            if n.opening { return Ok(prog("opening")); }
            if let Some(p) = &n.pending {
                return Ok(LinkProgress { phase: "confirm".into(), identity: Some(ConfirmIdentity {
                    user_id: p.user_id.clone(), username: p.username.clone(), discriminator: p.discriminator, approved_by_device_name: p.device_name.clone() }), ..Default::default() });
            }
            (n.link_id.clone(), n.code.clone(), n.via_invite)
        };
        let r: Value = match self.api.request(Method::GET, &format!("/link/sessions/{link_id}"), None::<&()>, false).await {
            Ok(v) => v,
            Err(e) if e.is_transient() => return Ok(prog("waiting")),
            Err(e) => return Err(e.into()),
        };
        let exp = r.get("expires_in_s").and_then(Value::as_u64).unwrap_or(0) as u32;
        let state = s(&r, "state").unwrap_or_default();
        let terminal = |p: LinkProgress| { if let Some(n) = NEW.lock().unwrap().as_mut() { n.terminal = Some(p.clone()); } p };
        Ok(match state.as_str() {
            "pending" => LinkProgress { phase: "waiting".into(), code: via_invite.then_some(code), expires_in_s: exp, ..Default::default() },
            "scanned" => LinkProgress { phase: "scanned".into(), code: Some(code), expires_in_s: exp, ..Default::default() },
            "approving" => LinkProgress { phase: "approving".into(), expires_in_s: exp, ..Default::default() },
            "denied" => { let locked = s(&r, "reason").as_deref() == Some("locked"); terminal(LinkProgress { phase: "denied".into(), locked, ..Default::default() }) }
            "expired" => terminal(prog("expired")),
            "claimed" => terminal(LinkProgress { phase: "error".into(), message: Some("This sign-in was completed elsewhere. Please show a new code.".into()), ..Default::default() }),
            "granted" => {
                let Some(env) = s(&r, "envelope_b64") else {
                    return Ok(terminal(LinkProgress { phase: "error".into(), message: Some("Sign-in response was incomplete. Please try again.".into()), ..Default::default() }));
                };
                if let Some(n) = NEW.lock().unwrap().as_mut() { n.opening = true; }
                let out = self.open_and_claim(&link_id, &env).await;
                if let Some(n) = NEW.lock().unwrap().as_mut() { n.opening = false; }
                match out {
                    Ok(p) => p,
                    // The connection dropped: nothing was lost (the grant stays on the server; a claim that already
                    // succeeded is remembered above). Stay on "opening" and retry on the next tick instead of giving up.
                    Err(SyncError::Net(ref ne)) if matches!(ne, cl_net::NetError::Offline(_) | cl_net::NetError::Timeout) => prog("opening"),
                    Err(e) => {
                        // L10: the claim already minted a live session; a failure after it must not leave that session behind on the server.
                        let minted = self.take_minted_refresh();
                        self.api.set_tokens(None);
                        if let Some(r) = minted { self.link_revoke(&r).await; }
                        terminal(LinkProgress { phase: "error".into(), message: Some(e.to_string()), ..Default::default() })
                    }
                }
            }
            _ => prog("waiting"),
        })
    }

    async fn open_and_claim(&self, link_id: &str, envelope_b64: &str) -> Result<LinkProgress> {
        let resumed = NEW.lock().unwrap().as_ref().and_then(|n| n.claimed.clone());
        let (access, refresh, user_id, approver_name) = if let Some(c) = resumed { c } else {
            let grant = {
                let g = NEW.lock().unwrap();
                let n = g.as_ref().ok_or_else(|| st("No sign-in is in progress."))?;
                lk::open_link_grant(envelope_b64, n.ek_priv.as_ref(), &n.ek_pub_b64, link_id).map_err(|e| SyncError::Crypto(e.to_string()))?
            };
            let (access, refresh, user_id) = if grant.v == 2 {
                let secret = grant.claim_secret.clone().unwrap_or_default();
                let r: Value = self.api.request(Method::POST, &format!("/link/sessions/{link_id}/claim"), Some(&json!({ "claim_secret": secret })), false).await?;
                (s(&r, "access_token").unwrap_or_default(), s(&r, "refresh_token").unwrap_or_default(), s(&r, "user_id").unwrap_or_default())
            } else {
                (grant.access_token.clone().unwrap_or_default(), grant.refresh_token.clone().unwrap_or_default(), grant.user_id.clone())
            };
            if access.is_empty() || refresh.is_empty() { return Err(st("Sign-in response was incomplete. Please try again.")); }
            let c = (access, refresh, user_id, grant.approved_by_device_name.clone());
            if let Some(n) = NEW.lock().unwrap().as_mut() { n.claimed = Some(c.clone()); }
            c
        };
        // QR-1: the AUTHORITATIVE identity for the NEW token is `/auth/me`; the grant's own user id is only the fallback when `/auth/me` returns no id.
        self.api.set_tokens(Some(TokenPair { access: access.clone(), refresh: refresh.clone() }));
        let me: Value = self.api.request(Method::GET, "/auth/me", None::<&()>, true).await
            .map_err(|e| if e.is_transient() { SyncError::Net(e) } else { st("That code was approved by someone else's account. Do not sign in — show a new code.") })?;
        // sec-crypto: the identity comes from /auth/me ONLY. The grant's own `user_id` is attacker-influenced (it is what the approving
        // device claims), so it is never a fallback: an answer with no id or name is refused, not papered over.
        let _ = &user_id;
        let (uid, username) = me_identity(&me)?;
        let disc = me.get("discriminator").and_then(Value::as_u64).map(|d| d as u32);
        let ident = ConfirmIdentity { user_id: uid.clone(), username: username.clone(), discriminator: disc, approved_by_device_name: approver_name.clone() };
        if let Some(n) = NEW.lock().unwrap().as_mut() {
            n.pending = Some(PendingSignIn { user_id: uid, access, refresh, device_name: approver_name, username, discriminator: disc });
        }
        Ok(LinkProgress { phase: "confirm".into(), identity: Some(ident), ..Default::default() })
    }

    /// "Continue": the person looked at the account and it is theirs — persist the session,
    /// register this device and purge the server-side session.
    pub async fn link_confirm(&self) -> Result<()> {
        let (p, link_id, cand) = {
            let mut g = NEW.lock().unwrap();
            let n = g.as_mut().ok_or_else(|| st("No sign-in is in progress."))?;
            (n.pending.take().ok_or_else(|| st("Nothing to confirm."))?, n.link_id.clone(), n.cand.clone())
        };
        self.api.set_tokens(None);
        let res = self.finish_sign_in_with(&p.user_id, TokenPair { access: p.access.clone(), refresh: p.refresh.clone() }, Some(crate::account_switch::Resume::Link { link_id: link_id.clone(), cand })).await;
        if res.is_err() {
            self.api.set_tokens(None);
            self.clear_new();
            // L10: the claim minted this session. An account switch waits for the person's answer and RESUMES with these tokens, so only a real
            // failure revokes.
            if !matches!(res, Err(SyncError::AccountSwitchRequired)) { self.link_revoke(&p.refresh).await; }
            return res;
        }
        let _: std::result::Result<Value, _> = self.api.request(Method::DELETE, &format!("/link/sessions/{link_id}"), None::<&()>, true).await;
        self.clear_new();
        Ok(())
    }

    /// The refresh token of a session this attempt already minted (claimed) but the person has not confirmed. Read it BEFORE
    /// [`Engine::link_cancel`] — a refused / abandoned sign-in must not leave a live session behind on the server.
    pub fn link_minted_refresh(&self) -> Option<String> {
        NEW.lock().unwrap().as_ref().and_then(|n| n.pending.as_ref().map(|p| p.refresh.clone()).or_else(|| n.claimed.as_ref().map(|c| c.1.clone())))
    }

    /// Best-effort: end the session a refused / abandoned QR sign-in minted (desktop's `rejectAccount` leaves it to expire in 30 days).
    pub async fn link_revoke(&self, refresh: &str) { let _ = self.api.logout(refresh).await; }

    /// The refresh token of the claimed-but-unconfirmed session, taken OUT of the slot so it is revoked once.
    fn take_minted_refresh(&self) -> Option<String> {
        let mut g = NEW.lock().unwrap();
        let n = g.as_mut()?;
        n.claimed.take().map(|c| c.1).or_else(|| n.pending.take().map(|p| p.refresh))
    }

    /// Is a new-device sign-in half done (slot occupied)?
    pub(crate) fn link_is_open(&self) -> bool { NEW.lock().unwrap().is_some() }

    /// "This isn't my account" / Cancel: discard everything, persist nothing. L10: a session the claim already minted is revoked on the
    /// server (best effort, in the background; the explicit [`Engine::link_revoke`] callers do it inline and a second revoke is harmless).
    pub fn link_cancel(&self) {
        let minted = self.take_minted_refresh();
        self.api.set_tokens(None);
        self.clear_new();
        if let Some(r) = minted {
            if let Ok(h) = tokio::runtime::Handle::try_current() { let e = self.arc(); h.spawn(async move { e.link_revoke(&r).await; }); }
        }
    }

    // ── APPROVER: scan a new device's QR ─────────────────────────────────────

    /// Scan a desktop's / phone's sign-in QR. Announces the scan (the new device then shows its
    /// six digits) and returns what the approval needs from this person.
    pub async fn link_scan(&self, qr_text: &str) -> Result<ApproverPreview> {
        let q = lk::parse_link_qr(qr_text).ok_or_else(|| st("That isn't a Cipherline sign-in code."))?;
        let (link_id, ek_pub_b64) = match q {
            lk::LinkQr::Link { link_id, ek_pub_b64 } => (link_id, ek_pub_b64),
            // A computer's "Sign in on your phone" code: it is for a phone that is signed OUT, and this one is signed in.
            lk::LinkQr::Invite { .. } => return Err(st("That code is shown by a signed-in computer for a phone that is signed out, and this phone is already signed in. On the phone you want to sign in, choose Sign in with a QR code → Scan a code from your computer.")),
            // The retired desktop "Transfer data" code (history moves by the own-device LAN transfer now).
            lk::LinkQr::Xfer { .. } => return Err(st(crate::history_offer::RETIRED_XFER_CODE)),
        };
        let r: Value = self.api.request(Method::POST, &format!("/link/sessions/{link_id}/scan"), Some(&json!({})), true).await.map_err(|e| match e {
            cl_net::NetError::Api { status: 404, .. } => st("That code has expired. Ask the other device to show a new one."),
            other => SyncError::from(other),
        })?;
        let fp = lk::link_fingerprint(&ek_pub_b64).map_err(|e| SyncError::Crypto(e.to_string()))?;
        let v = r.get("v").and_then(Value::as_u64).unwrap_or(1) as u8;
        APPROVER.lock().unwrap().get_or_insert_with(HashMap::new)
            .insert(link_id.clone(), ApproverCtx { ek_pub_b64, identity_key: s(&r, "identity_key_pub_b64"), v });
        Ok(ApproverPreview {
            link_id, device_label: s(&r, "device_label").unwrap_or_else(|| "Unknown device".into()), platform: s(&r, "platform"), fingerprint: fp,
            requires_code: r.get("requires_code").and_then(Value::as_bool).unwrap_or(v == 2),
            requires_2fa: r.get("requires_2fa").map_or(false, |x| !x.is_null()),
            expires_in_s: r.get("expires_in_s").and_then(Value::as_u64).unwrap_or(0) as u32,
        })
    }

    /// Approve: signed by this device's identity key, then seal the claim secret to the new
    /// device's key (the one from the QR / the invite poll) and post the grant.
    pub async fn link_approve(&self, link_id: &str, code: Option<String>, totp: Option<String>, backup: Option<String>) -> Result<ApproveOutcome> {
        let (ek, new_key, v) = {
            let g = APPROVER.lock().unwrap();
            let c = g.as_ref().and_then(|m| m.get(link_id)).ok_or_else(|| st("Scan the code again."))?;
            (c.ek_pub_b64.clone(), c.identity_key.clone(), c.v)
        };
        let user_id = self.user_id().ok_or_else(|| st("not signed in"))?;
        let device_id = self.device_id().ok_or_else(|| st("no device"))?;
        let mut body = serde_json::Map::new();
        if let Some(c) = code.filter(|c| !c.is_empty()) { body.insert("code".into(), json!(c.split_whitespace().collect::<String>())); }
        if let Some(t) = totp.filter(|c| !c.is_empty()) { body.insert("totp_code".into(), json!(t.split_whitespace().collect::<String>())); }
        else if let Some(b) = backup.filter(|c| !c.is_empty()) { body.insert("backup_code".into(), json!(b.trim())); }
        // Device approval: the signature commits to the key the new device advertised.
        let ts = now_ms().div_euclid(1000);
        let msg = lk::link_approve_message(&user_id, &device_id, link_id, new_key.as_deref(), ts);
        let sig = cl_crypto::keys::sign(&self.identity()?, msg.as_bytes());
        body.insert("approver_sig_b64".into(), json!(cl_crypto::encoding::b64(&sig)));
        body.insert("approver_ts".into(), json!(ts));
        let r: Value = match self.api.request(Method::POST, &format!("/link/sessions/{link_id}/approve"), Some(&Value::Object(body)), true).await {
            Ok(v) => v,
            Err(cl_net::NetError::Api { status, message, code, .. }) if (400..500).contains(&status) && status != 401 => {
                return Ok(ApproveOutcome::Rejected { code, message });
            }
            Err(e) => return Err(e.into()),
        };
        if v != 2 || r.get("v").and_then(Value::as_u64) != Some(2) {
            return Err(st("The server answered in a form this app does not support. Please update Cipherline."));
        }
        let issued = chrono_now_iso();
        let envelope = lk::seal_link_grant_v2(link_id, &s(&r, "user_id").unwrap_or(user_id), &s(&r, "claim_secret").unwrap_or_default(),
            &s(&r, "approved_by_device_id").unwrap_or(device_id), &s(&r, "approved_by_device_name").unwrap_or_default(), &issued, &ek)
            .map_err(|e| SyncError::Crypto(e.to_string()))?;
        let _: Value = self.api.request(Method::POST, &format!("/link/sessions/{link_id}/grant"), Some(&json!({ "envelope_b64": envelope })), true).await?;
        Ok(ApproveOutcome::Done)
    }

    /// "Not me": burn the session so the device that is showing it can never be approved.
    pub async fn link_deny(&self, link_id: &str) -> Result<()> {
        let _: Value = self.api.request(Method::POST, &format!("/link/sessions/{link_id}/deny"), Some(&json!({})), true).await?;
        APPROVER.lock().unwrap().get_or_insert_with(HashMap::new).remove(link_id);
        Ok(())
    }

    // ── APPROVER: this phone shows an invite QR for a NEW device to scan ─────

    pub async fn invite_create(&self) -> Result<InviteShown> {
        let r: Value = self.api.request(Method::POST, "/link/invites", Some(&json!({})), true).await?;
        let id = s(&r, "invite_id").ok_or_else(|| st("The server's answer was incomplete."))?;
        if is_hostile_id(&id) { return Err(st("The sign-in code was malformed. Please try again.")); }
        Ok(InviteShown { qr_text: lk::build_invite_qr(&id), invite_id: id, expires_in_s: r.get("ttl_s").and_then(Value::as_u64).unwrap_or(120) as u32 })
    }

    pub async fn invite_poll(&self, invite_id: &str) -> Result<InviteProgress> {
        let r: Value = self.api.request(Method::GET, &format!("/link/invites/{invite_id}"), None::<&()>, true).await?;
        let state = s(&r, "state").unwrap_or_default();
        if let Some(ek) = s(&r, "ek_pub_b64") {
            APPROVER.lock().unwrap().get_or_insert_with(HashMap::new)
                .insert(invite_id.into(), ApproverCtx { ek_pub_b64: ek, identity_key: s(&r, "identity_key_pub_b64"), v: 2 });
        }
        Ok(InviteProgress {
            state, device_label: s(&r, "device_label"), platform: s(&r, "platform"),
            requires_2fa: r.get("requires_2fa").map_or(false, |x| !x.is_null()),
            locked: s(&r, "reason").as_deref() == Some("locked"),
            expires_in_s: r.get("expires_in_s").and_then(Value::as_u64).unwrap_or(0) as u32,
        })
    }
}

/// RFC 3339 UTC with milliseconds (what `Date.toISOString()` writes).
pub(crate) fn iso_now() -> String { chrono_now_iso() }

fn chrono_now_iso() -> String {
    let ms = now_ms();
    let (secs, milli) = (ms.div_euclid(1000), ms.rem_euclid(1000));
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{milli:03}Z", rem / 3600, (rem % 3600) / 60, rem % 60)
}

const SOMEONE_ELSE: &str = "That code was approved by someone else's account. Do not sign in — show a new code.";

/// The account a freshly claimed token really belongs to, from `/auth/me` alone.
fn me_identity(me: &Value) -> Result<(String, String)> {
    let uid = s(me, "user_id").or_else(|| s(me, "id")).filter(|u| !u.is_empty()).ok_or_else(|| st(SOMEONE_ELSE))?;
    let username = s(me, "username").filter(|u| !u.is_empty()).ok_or_else(|| st(SOMEONE_ELSE))?;
    Ok((uid, username))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::EngineConfig;

    #[test]
    fn the_identity_of_a_claimed_token_never_falls_back_to_the_grants_user_id() {
        // Before the fix a /auth/me answer without an id silently adopted the grant's `user_id`.
        assert!(me_identity(&json!({ "username": "eve" })).is_err());
        assert!(me_identity(&json!({ "user_id": "", "username": "eve" })).is_err());
        assert!(me_identity(&json!({ "user_id": "u1" })).is_err());
        assert_eq!(me_identity(&json!({ "id": "u1", "username": "eve" })).unwrap(), ("u1".to_owned(), "eve".to_owned()));
        let e = me_identity(&json!({})).unwrap_err().to_string();
        assert!(e.contains("approved by someone else's account"), "{e}");
    }

    fn engine() -> std::sync::Arc<Engine> {
        Engine::open(EngineConfig {
            db_path: None, db_key: [9; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
                platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap()
    }
    fn rt() -> tokio::runtime::Runtime { tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap() }
    const ID: &str = "AbCdEfGhIjKlMnOpQrStUv";
    const KEY: &str = "Qem76G_aUlGv1uuVKBWb-d3J_keJhc6N4Az0UsoURRQ";

    /// Each wrong kind of QR is refused BEFORE any request (the engine points at a dead port, so a request would be a different error).
    #[test]
    fn scanning_the_wrong_kind_of_code_fails_with_a_clear_message_and_no_request() {
        let e = engine();
        let msg = |r: Result<ShownLink>| r.unwrap_err().to_string();
        let join = |q: &str| msg(rt().block_on(e.link_join_invite(q)));
        assert!(join("https://example.com/").contains("isn't a Cipherline sign-in code"));
        assert!(join("garbage").contains("isn't a Cipherline sign-in code"));
        assert!(join("https://cipherline.chat/invite/abc123").contains("isn't a Cipherline sign-in code"));
        // A computer's own sign-in code scanned by a signed-OUT phone: wrong direction, and says what to do.
        assert!(join(&format!("cipherline://link/1?i={ID}&k={KEY}")).contains("already signed in"));
        // A transfer code is not a sign-in code either.
        assert!(join(&format!("cipherline://xfer/1?t={ID}")).contains("isn't a Cipherline sign-in code"));
        let scan = |q: &str| rt().block_on(e.link_scan(q)).unwrap_err().to_string();
        assert!(scan("garbage").contains("isn't a Cipherline sign-in code"));
        // A signed-in phone scanning a computer's invite (meant for a signed-out phone).
        assert!(scan(&format!("cipherline://invite/1?i={ID}")).contains("phone that is signed out"));
        assert!(scan(&format!("cipherline://xfer/1?t={ID}")).contains("transfer code"));
        // No session was started by any of them.
        assert!(rt().block_on(e.link_poll()).unwrap_err().to_string().contains("No sign-in is in progress"));
    }

    #[test]
    fn iso_timestamp_shape() {
        let t = super::chrono_now_iso();
        assert_eq!(t.len(), 24);
        assert!(t.starts_with("20") && t.ends_with('Z') && &t[10..11] == "T");
    }
}
