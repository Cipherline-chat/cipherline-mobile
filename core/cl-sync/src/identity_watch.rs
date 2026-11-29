//! Identity watch + safety-number verification (desktop `SafetyVerificationModal`, `senderTrust.ts`
//! warning lifecycle, `UnverifiedDeviceBanner`, `safetyVerifyHint.ts`).
//!
//! A DM peer's identity can change under you: a device you pinned presents another key
//! (`key_changed`), or a contact you have verified shows a key you never vouched for
//! (`unrecognized_verified`, the shape a forged sender takes). Both raise a PERSISTED warning for
//! that contact (`identity_warn:<user>`), exactly like desktop's `senderWarningStore`: it survives a
//! restart and only an explicit act retires it (verify, acknowledge, dismiss). The warning is
//! DM-only (owner 2026-11-07): nothing here is ever asked of a group or a channel.
//!
//! Producers: the envelope pipeline (`authorship::judge`) and [`Engine::identity_watch`], a fresh
//! read of the conversation's device roster. A plain first contact (a never-seen device of a
//! contact you have NOT verified) is pinned silently — warning on it would train the warning away.
//!
//! Verification state lives in `verified_keys:<user>` (sorted list of identity keys the person
//! confirmed out of band), shared with `safety.rs` and `contact_trust.rs`.
use std::sync::OnceLock;
use std::time::Instant;

use cl_net::api::now_ms;
use cl_store::repo;
use serde_json::{json, Value};

use cl_net::dto::ConversationDevice;

use crate::engine::{Engine, EngineEvent};
use crate::{Result, SyncError};

/// `OwnDataChanged` slot: a contact's identity warning was raised or retired — re-read it.
pub const WARNING_SLOT: &str = "identity_warning";

const WARN: &str = "identity_warn:";
const RESOLVED: &str = "identity_warn_resolved:";
const HINT_DONE: &str = "safety_hint_done";

/// Desktop `HINT_MIN_PER_SIDE` / `HINT_QUIET_START_MS`.
pub const HINT_MIN_PER_SIDE: u32 = 5;
pub const HINT_QUIET_START_MS: u64 = 60_000;

static STARTED: OnceLock<Instant> = OnceLock::new();

/// Mark the app's start (the hint stays quiet for the first minute). Idempotent.
pub fn app_started() {
    STARTED.get_or_init(Instant::now);
}

fn since_start_ms() -> u64 {
    STARTED.get().map_or(u64::MAX, |t| t.elapsed().as_millis() as u64)
}

/// Desktop `verdictMessage` / `trustLabel` / `SEVERE` for the two verdicts native can derive.
#[derive(Clone, Debug, PartialEq)]
pub struct IdentityWarning {
    /// `key_changed` | `unrecognized_verified`
    pub verdict: String,
    pub device_id: String,
    pub pub_b64: String,
    pub label: String,
    pub message: String,
    /// Forgery-shaped (red + `SEVERE_NOTE`), as opposed to "they probably reinstalled".
    pub severe: bool,
}

pub fn verdict_label(verdict: &str) -> &'static str {
    match verdict {
        "key_changed" => "Safety number changed",
        "unrecognized_verified" => "Unvouched device",
        "unattributed" => "Key not published",
        NEW_DEVICE => "New device",
        _ => "Identity warning",
    }
}

pub fn verdict_message(verdict: &str, name: &str) -> String {
    match verdict {
        "key_changed" => format!("{name}'s safety number changed since you last verified. This can happen if they reinstalled or added a device — or if someone is intercepting your messages."),
        "unrecognized_verified" => format!("This came from a device of {name} that you have not verified, even though you have verified them before. Verify their new safety number before trusting it."),
        NEW_DEVICE => format!("{name} has a device you never verified, even though you verified them before. Nothing is sent to it until you verify {name} again, or choose to dismiss this."),
        "unattributed" => format!("{name}'s account does not publish the key this was signed with. Treat it as unverified — it may not be from them at all."),
        _ => String::new(),
    }
}

/// Verdict raised by the SEND-TIME hold (`new_device_hold.rs`): the server's device list for a verified DM contact names a device
/// whose identity key was not in the set the person verified. Not "severe": nothing was received from it, and the send is held.
pub const NEW_DEVICE: &str = "new_device";

/// The sentence appended for the forgery-shaped verdicts. Desktop's version says keys are
/// "being refused"; that was never true here: `authorship` accepts a device the server's own
/// directory lists (Verdict::Verified) and only raises this warning, and nothing gates call or
/// channel keys on it. Desktop itself now accepts such a device's CALL keys with a warning
/// (2026-11-25). Say what this app actually does, and keep the nudge to verify.
pub const SEVERE_NOTE: &str = "Calls and channel keys from this device still work because your server lists it for them. Verify it to be sure it’s really theirs.";

pub const HINT_TITLE: &str = "Make sure it’s really them";
pub const HINT_PRIMARY: &str = "Compare now";
pub const HINT_SECONDARY: &str = "Not now";
pub fn hint_body(name: &str) -> String {
    format!("Compare safety numbers with {name} once, in person or on a call. If they match, nobody is sitting in the middle.")
}

/// One of the contact's devices with this device's safety number for it.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceNumber {
    pub device_id: String,
    pub pub_b64: String,
    /// Twelve space-separated groups of five, or `None` when the key is unusable.
    pub number: Option<String>,
    pub verified: bool,
    /// The identity key differs from the one pinned for this device (a changed key).
    pub key_changed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SafetyOverview {
    /// Your code (contact code over all your devices), for them to compare.
    pub my_code: Option<String>,
    pub my_device_count: u32,
    /// What their code must be, from this device's own fetch of their keys.
    pub their_device_count: u32,
    pub devices: Vec<DeviceNumber>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CodeOutcome {
    Match,
    Mismatch,
    Malformed(String),
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

impl Engine {
    pub(crate) fn verified_set(&self, user_id: &str) -> Vec<String> {
        self.with_store(|s| repo::meta_get(s.conn(), &format!("verified_keys:{user_id}"))).ok().flatten()
            .and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok()).unwrap_or_default()
    }

    pub(crate) fn write_verified_set(&self, user_id: &str, set: Vec<String>) -> Result<()> {
        let json = serde_json::to_string(&sorted(set)).unwrap_or_default();
        self.with_store(|s| repo::meta_set(s.conn(), &format!("verified_keys:{user_id}"), &json))?;
        Ok(())
    }

    pub(crate) fn resolved_pubs(&self, user_id: &str) -> Vec<String> {
        self.with_store(|s| repo::meta_get(s.conn(), &format!("{RESOLVED}{user_id}"))).ok().flatten()
            .and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
    }

    fn stored_warning(&self, user_id: &str) -> Option<(String, String, String)> {
        let durable = (|| {
            let j = self.with_store(|s| repo::meta_get(s.conn(), &format!("{WARN}{user_id}"))).ok().flatten()?;
            let v: Value = serde_json::from_str(&j).ok()?;
            Some((v["verdict"].as_str()?.to_owned(), v["device_id"].as_str().unwrap_or("").to_owned(), v["pub"].as_str()?.to_owned()))
        })();
        durable.or_else(|| self.session_warn.lock().unwrap_or_else(|e| e.into_inner()).get(user_id).cloned())
    }

    /// The unresolved warning for this contact, if any (local state only).
    pub fn identity_warning(&self, user_id: &str, display_name: &str) -> Option<IdentityWarning> {
        let (verdict, device_id, pub_b64) = self.stored_warning(user_id)?;
        let name = if display_name.trim().is_empty() { "This contact" } else { display_name };
        Some(IdentityWarning {
            label: verdict_label(&verdict).into(),
            message: verdict_message(&verdict, name),
            severe: verdict == "unrecognized_verified" || verdict == "unattributed",
            verdict, device_id, pub_b64,
        })
    }

    /// Contacts with an unresolved warning (the chat list's red marker).
    pub fn identity_warning_users(&self) -> Vec<String> {
        let mut users: Vec<String> = self.with_read(|s| -> Vec<String> {
            let mut st = match s.conn().prepare("SELECT key FROM meta WHERE key LIKE 'identity_warn:%'") { Ok(s) => s, Err(_) => return vec![] };
            st.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().map(|k| k[WARN.len()..].to_owned()).collect()).unwrap_or_default()
        });
        for u in self.session_warn.lock().unwrap_or_else(|e| e.into_inner()).keys() { if !users.contains(u) { users.push(u.clone()); } }
        users
    }

    /// A warning derived from the server's DEVICE DIRECTORY (unsigned, free for a hostile server to produce): kept for this
    /// session only, never written to the store or a backup, never pinning anything (desktop `directoryKeyWatch`: "evidence
    /// that was cheap to obtain is not durable evidence"). A key the person already answered never re-raises it.
    pub(crate) fn raise_session_identity_warning(&self, user_id: &str, verdict: &str, device_id: &str, pub_b64: &str) {
        if self.resolved_pubs(user_id).iter().any(|p| p == pub_b64) { return; }
        {
            let mut m = self.session_warn.lock().unwrap_or_else(|e| e.into_inner());
            if m.get(user_id).is_some_and(|(v, d, p)| v == verdict && d == device_id && p == pub_b64) { return; }
            if m.len() >= 512 && !m.contains_key(user_id) { return; } // bounded: a flood cannot grow it
            m.insert(user_id.to_owned(), (verdict.to_owned(), device_id.to_owned(), pub_b64.to_owned()));
        }
        self.emit(EngineEvent::OwnDataChanged(WARNING_SLOT.into()));
    }

    /// Raise (or keep) the warning. A key already answered by the person never re-raises it.
    pub(crate) fn raise_identity_warning(&self, user_id: &str, verdict: &str, device_id: &str, pub_b64: &str) {
        if self.resolved_pubs(user_id).iter().any(|p| p == pub_b64) { return; }
        if let Some((old, _, old_pub)) = self.stored_warning(user_id) {
            // key_changed outranks the forgery-shaped verdict only by recency of the same key; keep
            // the standing one unless this is a different key (the newest evidence wins).
            if old_pub == pub_b64 && (old == verdict || old == "key_changed") { return; }
        }
        let v = json!({ "verdict": verdict, "device_id": device_id, "pub": pub_b64, "at": now_ms() }).to_string();
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("{WARN}{user_id}"), &v));
        self.emit(EngineEvent::OwnDataChanged(WARNING_SLOT.into()));
    }

    fn clear_identity_warning(&self, user_id: &str) {
        if self.stored_warning(user_id).is_none() { return; }
        self.session_warn.lock().unwrap_or_else(|e| e.into_inner()).remove(user_id);
        let _ = self.with_store(|s| repo::meta_delete(s.conn(), &format!("{WARN}{user_id}")));
        self.emit(EngineEvent::OwnDataChanged(WARNING_SLOT.into()));
    }

    /// Desktop `pinAndDetect`'s verdict for one device claim: pins a never-seen device (TOFU) and
    /// reports `key_changed` (pinned to another key) or `unrecognized_verified` (the contact has
    /// verified keys and this is none of them). `None` = nothing to warn about.
    ///
    /// `pin_first_sight` is true ONLY for a claim that arrived inside an authenticated envelope (desktop `pinAndDetect` ->
    /// `recordFirstSeen`). A row read from the server's device directory must never create or change a pin (the server
    /// would be seeding the trust anchor): those callers pass false and get a read-only verdict.
    pub(crate) fn evaluate_peer_device(&self, user_id: &str, device_id: &str, pub_b64: &str, pin_first_sight: bool) -> Option<&'static str> {
        let pinned = self.with_store(|s| repo::pin(s.conn(), user_id, device_id)).ok().flatten();
        match pinned {
            Some(p) if p != pub_b64 => return Some("key_changed"),
            Some(_) => {}
            None if pin_first_sight => { let _ = self.with_store(|s| repo::set_pin(s.conn(), user_id, device_id, pub_b64, now_ms())); }
            None => {}
        }
        let verified = self.verified_set(user_id);
        if !verified.is_empty() && !verified.iter().any(|v| v == pub_b64) { Some("unrecognized_verified") } else { None }
    }

    /// Judge + raise for one claim (used by the pipeline and the roster watch).
    pub(crate) fn watch_claim(&self, user_id: &str, device_id: &str, pub_b64: &str) {
        if let Some(verdict) = self.evaluate_peer_device(user_id, device_id, pub_b64, true) {
            self.raise_identity_warning(user_id, verdict, device_id, pub_b64);
        }
    }

    /// Judge the devices a DIRECTORY fetch listed for a DM peer, read-only (see `evaluate_peer_device`). Runs from the core on
    /// every fetch of a conversation's roster, whether or not any screen asks. `full` = also the verified-contact
    /// `unrecognized_verified` shape (the explicit `identity_watch`); automatic fetches only report `key_changed`, because
    /// "a verified contact has a device you never vouched for" is the normal case and must not train the warning away
    /// (desktop `directoryKeyWatch`). Returns whether anything was raised.
    pub(crate) fn watch_directory(&self, conversation_id: &str, roster: &[ConversationDevice], full: bool) -> bool {
        let Some(peer) = self.dm_peer(conversation_id) else { return false };
        // Stale devices stop counting (and unverified dead pins go) as soon as the server's list no longer names them.
        self.reconcile_pins(&peer, roster);
        let mut raised = false;
        for d in roster.iter().filter(|d| d.user_id == peer).take(32) {
            let Some(p) = d.identity_pub_b64.as_deref() else { continue };
            match self.evaluate_peer_device(&peer, &d.device_id, p, false) {
                Some("key_changed") => { self.raise_session_identity_warning(&peer, "key_changed", &d.device_id, p); raised = true; }
                Some(v) if full => { self.raise_session_identity_warning(&peer, v, &d.device_id, p); raised = true; }
                _ => {}
            }
        }
        raised
    }

    /// Send-time check of the recipient list the server just produced for a DM (desktop's directory watch, plus one hold
    /// desktop does not make): a device the user has PINNED now presenting another key is raised; and when the contact is
    /// VERIFIED the message is HELD (`Some(reason)`) instead of being wrapped to that key, until the person answers the
    /// banner (acknowledge re-pins, verify, or dismiss). Reinstalls mint a new device id and are not affected. For an
    /// unverified contact the message still goes out (desktop parity), with the warning raised.
    pub(crate) fn send_trust_hold(&self, conversation_id: &str, roster: &[ConversationDevice]) -> Option<String> {
        let peer = self.dm_peer(conversation_id)?;
        self.watch_directory(conversation_id, roster, false);
        let verified = !self.verified_set(&peer).is_empty();
        if !verified { return None; }
        let changed = self.pinned_key_changed(&peer, roster, &self.resolved_pubs(&peer));
        if changed { return Some("A verified contact's safety number changed: not sent until you review it.".to_owned()); }
        self.hold_for_unvouched_device(&peer, roster)
    }

    /// A device of `peer` that is PINNED here is listed with another key, and the person has not answered that key.
    pub(crate) fn pinned_key_changed(&self, peer: &str, roster: &[ConversationDevice], answered: &[String]) -> bool {
        roster.iter().filter(|d| d.user_id == peer).any(|d| {
            let Some(p) = d.identity_pub_b64.as_deref() else { return false };
            !answered.iter().any(|r| r == p) && self.with_store(|s| repo::pin(s.conn(), peer, &d.device_id)).ok().flatten().is_some_and(|pin| pin != p)
        })
    }

    pub(crate) fn dm_peer(&self, conversation_id: &str) -> Option<String> {
        self.with_read(|s| repo::conversations(s.conn())).ok()?.into_iter()
            .find(|c| c.id == conversation_id && c.kind == "dm").and_then(|c| c.other_user_id)
    }

    /// Re-read a DM's device roster (fresh) and judge every device of the peer. DM-only: for a
    /// group or channel this does nothing. Returns whether a warning is now standing for the peer.
    pub async fn identity_watch(&self, conversation_id: &str) -> bool {
        let Some(peer) = self.dm_peer(conversation_id) else { return false };
        if let Ok((_, roster)) = self.roster(conversation_id, std::time::Duration::ZERO).await {
            // Read-only: a device read from the directory is judged, never pinned.
            self.watch_directory(conversation_id, &roster, true);
        }
        self.stored_warning(&peer).is_some()
    }

    /// The person's answer to a standing warning. `acknowledge` (key_changed only) accepts the new
    /// key as that device's pin — unverified again; `dismiss` clears the alert without verifying
    /// (it returns if something else changes). Either way this exact key never re-raises it.
    pub fn resolve_identity_warning(&self, user_id: &str, action: &str) -> Result<()> {
        let Some((verdict, device_id, pub_b64)) = self.stored_warning(user_id) else { return Ok(()) };
        if action == "acknowledge" {
            if verdict != "key_changed" { return Err(SyncError::State("only a changed key can be acknowledged".into())); }
            let old = self.with_store(|s| repo::pin(s.conn(), user_id, &device_id)).ok().flatten();
            self.with_store(|s| s.conn().execute("UPDATE identity_pins SET identity_b64 = ?3 WHERE user_id = ?1 AND device_id = ?2", [user_id, &device_id, &pub_b64]))
                .map_err(|e| SyncError::State(e.to_string()))?;
            if let Some(old) = old {
                // The old key's out-of-band check no longer covers this device.
                let keep: Vec<String> = self.verified_set(user_id).into_iter().filter(|k| *k != old).collect();
                self.write_verified_set(user_id, keep)?;
            }
        } else if action != "dismiss" {
            return Err(SyncError::State("unknown action".into()));
        }
        let mut resolved = self.resolved_pubs(user_id);
        resolved.push(pub_b64);
        let _ = self.with_store(|s| repo::meta_set(s.conn(), &format!("{RESOLVED}{user_id}"), &serde_json::to_string(&sorted(resolved)).unwrap_or_default()));
        self.clear_identity_warning(user_id);
        // A send held for this contact (see `send_trust_hold`) goes out now rather than at its next back-off.
        let _ = repo::outbox_retry_now(self.store.lock().unwrap().conn(), now_ms());
        if tokio::runtime::Handle::try_current().is_ok() { self.spawn_outbox_flush(); }
        Ok(())
    }

    /// A verification was just recorded: a warning whose key is now vouched for is retired.
    pub(crate) fn after_verified(&self, user_id: &str) {
        // Achievements: a verified friend, counted locally (a user id in a set; nothing is sent).
        self.ach_note_verified(user_id);
        if let Some((_, _, p)) = self.stored_warning(user_id) {
            if self.verified_set(user_id).iter().any(|v| *v == p) { self.clear_identity_warning(user_id); return; }
        }
        // The trust badge changed even when no warning stood.
        self.emit(EngineEvent::OwnDataChanged(WARNING_SLOT.into()));
    }

    /// The contact's devices from this device's own directory fetch.
    pub async fn identity_devices(&self, user_id: &str) -> Result<Vec<(String, String)>> {
        if user_id.is_empty() || user_id.len() > 64 || !user_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(SyncError::State("no such user".into()));
        }
        let v: Value = self.api.request(cl_net::reqwest::Method::GET, &format!("/keys/identity_keys?user_id={user_id}"), None::<&()>, true).await?;
        Ok(v.as_array().into_iter().flatten().filter_map(|b| Some((b["device_id"].as_str()?.to_owned(), b["identity_key_pub_b64"].as_str()?.to_owned()))).collect())
    }

    /// Everything the verification page shows for a contact.
    pub async fn safety_overview(&self, peer_user_id: &str) -> Result<SafetyOverview> {
        let me = self.user_id().ok_or_else(|| SyncError::State("not signed in".into()))?;
        let my_pub = self.identity_pub_b64()?;
        let devices = self.identity_devices(peer_user_id).await?;
        let verified = self.verified_set(peer_user_id);
        let mut rows = Vec::new();
        for (device_id, pub_b64) in &devices {
            let pinned = self.with_read(|s| repo::pin(s.conn(), peer_user_id, device_id)).ok().flatten();
            rows.push(DeviceNumber {
                number: cl_crypto::verification::safety_number_v2(&me, &my_pub, peer_user_id, pub_b64).ok(),
                verified: verified.iter().any(|v| v == pub_b64),
                key_changed: pinned.is_some_and(|p| p != *pub_b64),
                device_id: device_id.clone(),
                pub_b64: pub_b64.clone(),
            });
        }
        let (my_code, my_n) = match self.my_contact_code().await { Ok((c, n)) => (Some(c), n), Err(_) => (None, 0) };
        Ok(SafetyOverview { my_code, my_device_count: my_n, their_device_count: devices.len() as u32, devices: rows })
    }

    /// Quick verify: compare a typed or pasted code with the code this device computes for the
    /// contact's whole device set. A match verifies EVERY listed device; a mismatch marks nothing.
    pub async fn verify_typed_code(&self, peer_user_id: &str, typed: &str) -> Result<CodeOutcome> {
        let devices = self.identity_devices(peer_user_id).await?;
        let pubs: Vec<&str> = devices.iter().map(|(_, p)| p.as_str()).collect();
        let expected = cl_crypto::verification::contact_code(peer_user_id, &pubs).map_err(|e| SyncError::State(e.to_string()))?;
        match cl_crypto::verification::check_contact_code(&expected, typed) {
            cl_crypto::verification::CodeCheck::Malformed(r) => Ok(CodeOutcome::Malformed(r)),
            cl_crypto::verification::CodeCheck::Mismatch => Ok(CodeOutcome::Mismatch),
            cl_crypto::verification::CodeCheck::Match => {
                for (d, p) in &devices { let _ = self.with_store(|s| repo::set_pin_verified(s.conn(), peer_user_id, d, p, now_ms())); }
                self.write_verified_set(peer_user_id, pubs.iter().map(|p| (*p).to_owned()).collect())?;
                self.after_verified(peer_user_id);
                Ok(CodeOutcome::Match)
            }
        }
    }

    /// "These numbers match — mark this device verified". Only a key the directory lists NOW.
    pub async fn mark_device_verified(&self, peer_user_id: &str, device_id: &str, pub_b64: &str) -> Result<()> {
        let devices = self.identity_devices(peer_user_id).await?;
        if !devices.iter().any(|(d, p)| d == device_id && p == pub_b64) {
            return Err(SyncError::State("That device's key changed. Reopen this page and compare again.".into()));
        }
        // The person compared the numbers of exactly this key: it becomes the device's pin, replacing a stale one.
        let _ = self.with_store(|s| repo::set_pin_verified(s.conn(), peer_user_id, device_id, pub_b64, now_ms()));
        let mut set = self.verified_set(peer_user_id);
        set.push(pub_b64.to_owned());
        self.write_verified_set(peer_user_id, set)?;
        self.after_verified(peer_user_id);
        Ok(())
    }

    // ── the one-time "make sure it's really them" hint ──

    pub fn safety_hint_done(&self) -> bool {
        self.with_read(|s| repo::meta_get(s.conn(), HINT_DONE)).ok().flatten().as_deref() == Some("1")
    }

    pub fn mark_safety_hint_done(&self) {
        let _ = self.with_store(|s| repo::meta_set(s.conn(), HINT_DONE, "1"));
    }

    fn verified_anyone(&self) -> bool {
        self.with_read(|s| -> bool {
            let Ok(mut st) = s.conn().prepare("SELECT value FROM meta WHERE key LIKE 'verified_keys:%'") else { return false };
            st.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().any(|v| serde_json::from_str::<Vec<String>>(&v).is_ok_and(|a| !a.is_empty()))).unwrap_or(false)
        })
    }

    /// Desktop `safetyHintBlocker`: why the hint may not show right now (None = it may). Native
    /// has no "tips off" switch yet, so that rule is absent.
    pub fn safety_hint_blocker(&self, conversation_id: &str, in_call_here: bool) -> Option<&'static str> {
        self.safety_hint_blocker_at(conversation_id, in_call_here, since_start_ms())
    }

    pub(crate) fn safety_hint_blocker_at(&self, conversation_id: &str, in_call_here: bool, since_start: u64) -> Option<&'static str> {
        if self.safety_hint_done() { return Some("done"); }
        let me = self.user_id()?;
        let Some(peer) = self.dm_peer(conversation_id) else { return Some("not-a-dm") };
        if peer == me { return Some("self-chat"); }
        if self.contact_trust(&peer).level != "unverified" { return Some("trust-level"); }
        if self.stored_warning(&peer).is_some() { return Some("warning"); }
        if self.verified_anyone() { return Some("verified-someone"); }
        let (mut mine, mut theirs) = (0u32, 0u32);
        for m in self.with_read(|s| repo::messages(s.conn(), conversation_id, 400)).unwrap_or_default() {
            if !matches!(m.kind.as_str(), "text" | "server_invite" | "klipy_gif") || m.placeholder { continue; }
            if m.author_user_id.as_deref() == Some(me.as_str()) { mine += 1 } else { theirs += 1 }
        }
        if mine < HINT_MIN_PER_SIDE || theirs < HINT_MIN_PER_SIDE { return Some("thin-history"); }
        if in_call_here { return Some("in-call"); }
        if since_start < HINT_QUIET_START_MS { return Some("just-started"); }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::{keys as k, EngineConfig};
    use cl_net::ApiConfig;

    fn engine() -> std::sync::Arc<Engine> {
        let e = Engine::open(EngineConfig {
            db_path: None,
            db_key: [5; 32],
            api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(),
            media_dir: None,
        }).unwrap();
        e.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, "me").unwrap(); repo::meta_set(s.conn(), k::DEVICE_ID, "my-dev").unwrap(); });
        e
    }

    #[test]
    fn first_contact_is_silent_and_pinned() {
        let e = engine();
        assert_eq!(e.evaluate_peer_device("bob", "b1", "K1", true), None);
        assert_eq!(e.with_store(|s| repo::pin(s.conn(), "bob", "b1")).unwrap().as_deref(), Some("K1"));
        e.watch_claim("bob", "b2", "K2");
        assert!(e.identity_warning("bob", "Bob").is_none(), "a new device of an UNVERIFIED contact never warns");
    }

    #[test]
    fn changed_key_warns_and_acknowledge_repins_and_unverifies() {
        let e = engine();
        e.evaluate_peer_device("bob", "b1", "K1", true);
        e.write_verified_set("bob", vec!["K1".into()]).unwrap();
        assert_eq!(e.contact_trust("bob").level, "verified");
        e.watch_claim("bob", "b1", "K9");
        let w = e.identity_warning("bob", "Bob").expect("warning");
        assert_eq!((w.verdict.as_str(), w.severe, w.label.as_str()), ("key_changed", false, "Safety number changed"));
        assert!(w.message.starts_with("Bob's safety number changed since you last verified."));
        // Persisted in the store: a second engine call sees it; the pin did NOT move.
        assert_eq!(e.with_store(|s| repo::pin(s.conn(), "bob", "b1")).unwrap().as_deref(), Some("K1"));
        e.resolve_identity_warning("bob", "acknowledge").unwrap();
        assert!(e.identity_warning("bob", "Bob").is_none());
        assert_eq!(e.with_store(|s| repo::pin(s.conn(), "bob", "b1")).unwrap().as_deref(), Some("K9"));
        assert_eq!(e.contact_trust("bob").level, "unverified", "verified state reset for the changed device");
        // The same key never re-raises it.
        e.watch_claim("bob", "b1", "K9");
        assert!(e.identity_warning("bob", "Bob").is_none());
    }

    #[test]
    fn new_device_of_verified_contact_is_severe_and_dismiss_sticks() {
        let e = engine();
        e.evaluate_peer_device("bob", "b1", "K1", true);
        e.write_verified_set("bob", vec!["K1".into()]).unwrap();
        e.watch_claim("bob", "b1", "K1");
        assert!(e.identity_warning("bob", "Bob").is_none(), "the verified device itself is fine");
        e.watch_claim("bob", "b2", "K2");
        let w = e.identity_warning("bob", "Bob").unwrap();
        assert_eq!((w.verdict.as_str(), w.severe), ("unrecognized_verified", true));
        // The note shown with it must not claim keys are refused: they are accepted (authorship).
        assert!(!SEVERE_NOTE.contains("refused") && SEVERE_NOTE.contains("Verify"), "{SEVERE_NOTE}");
        assert_eq!(e.contact_trust("bob").level, "partially_verified");
        assert_eq!(e.identity_warning_users(), vec!["bob".to_string()]);
        assert!(e.resolve_identity_warning("bob", "acknowledge").is_err(), "only a changed key can be acknowledged");
        e.resolve_identity_warning("bob", "dismiss").unwrap();
        e.watch_claim("bob", "b2", "K2");
        assert!(e.identity_warning("bob", "Bob").is_none(), "dismissed for this key");
        e.watch_claim("bob", "b3", "K3");
        assert!(e.identity_warning("bob", "Bob").is_some(), "a different new key raises it again");
    }

    #[test]
    fn verifying_the_offending_key_retires_the_warning() {
        let e = engine();
        e.evaluate_peer_device("bob", "b1", "K1", true);
        e.write_verified_set("bob", vec!["K1".into()]).unwrap();
        e.watch_claim("bob", "b2", "K2");
        assert!(e.identity_warning("bob", "Bob").is_some());
        e.write_verified_set("bob", vec!["K1".into(), "K2".into()]).unwrap();
        e.after_verified("bob");
        assert!(e.identity_warning("bob", "Bob").is_none());
        assert_eq!(e.contact_trust("bob").level, "verified");
    }

    #[test]
    fn hint_rules() {
        let e = engine();
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: "c".into(), kind: "dm".into(), title: None, other_user_id: Some("bob".into()), created_at: "2026-01-01T00:00:00Z".into(), last_order_at: None, hidden_at: None }).unwrap());
        e.evaluate_peer_device("bob", "b1", "K1", true);
        assert_eq!(e.safety_hint_blocker_at("c", false, 120_000), Some("thin-history"));
        for i in 0..10 {
            let who = if i % 2 == 0 { "me" } else { "bob" };
            e.with_store(|s| repo::insert_message(s.conn(), &repo::Message {
                id: format!("m{i}"), conversation_id: "c".into(), author_user_id: Some(who.into()), author_device_id: None, kind: "text".into(),
                content_json: "{}".into(), body_text: Some("hi".into()), sent_at: format!("2026-01-01T00:00:{i:02}Z"), order_at: format!("2026-01-01T00:00:{i:02}Z"),
                status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
            }).unwrap());
        }
        assert_eq!(e.safety_hint_blocker_at("c", false, 1_000), Some("just-started"));
        assert_eq!(e.safety_hint_blocker_at("c", true, 120_000), Some("in-call"));
        assert_eq!(e.safety_hint_blocker_at("c", false, 120_000), None);
        e.mark_safety_hint_done();
        assert_eq!(e.safety_hint_blocker_at("c", false, 120_000), Some("done"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn verifying_the_real_numbers_replaces_a_stale_pin_so_a_changed_device_is_not_stuck() {
        // Live finding (sec-fix-core): after "acknowledge" had adopted a swapped key, a correct safety-number match left the old
        // pin in place (set_pin ignores a second key), so the device stayed "key changed" and its key distributions stayed refused.
        use std::sync::{Arc, Mutex};
        let log = Arc::new(Mutex::new(vec![]));
        let real = "REALKEY".to_string();
        let r2 = real.clone();
        let port = crate::key_pacing::tests::serve(log, move |m, p, _| match (m, p) {
            ("GET", x) if x.contains("/keys/identity_keys") => (200, serde_json::json!([{ "device_id": "d1", "identity_key_pub_b64": r2 }]).to_string()),
            _ => (200, "{}".into()),
        }).await;
        let dir = tempfile::tempdir().unwrap();
        let e = crate::key_owed::tests::open_at(port, &dir.path().join("v.db"));
        e.with_store(|s| repo::set_pin(s.conn(), "bob", "d1", "SWAPPEDKEY", 1)).unwrap();
        e.mark_device_verified("bob", "d1", &real).await.unwrap();
        assert_eq!(e.with_store(|s| repo::pin(s.conn(), "bob", "d1")).unwrap().as_deref(), Some("REALKEY"), "the verified key is now the pin");
        assert!(e.verified_set("bob").contains(&real));
    }
}
