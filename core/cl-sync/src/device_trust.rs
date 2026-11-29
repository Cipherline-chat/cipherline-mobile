//! Device approval (A12-A14), own-device alarm (E3 / BN-8) and the stale-device prompt (E4).
//! Desktop: `DeviceApprovalHost/Modal/Pending`, `DeviceResetBanner`, `OwnDeviceAlert` +
//! `ownDeviceLedger`, `StaleDevicesHost`; server `apps/api/src/devices`.
use cl_crypto::link as lk;
use cl_net::api::now_ms;
use cl_net::reqwest::Method;
use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::own_ledger::{self as ol, Alert, AlertKind, Ledger, Listed, SelfId};
use crate::{Result, SyncError};

pub const SLOT: &str = "device_trust";
const LEDGER_KEY: &str = "own_ledger_v1";
const LATEST_KEY: &str = "own_ledger_latest";

fn st(m: &str) -> SyncError { SyncError::State(m.into()) }
fn s(v: &Value, k: &str) -> Option<String> { v.get(k).and_then(Value::as_str).map(str::to_owned) }

/// Pure: the poll body -> [`OwnApproval`] (v12 fields included; an older server simply leaves them `None`).
pub(crate) fn own_approval_of(v: &Value, status: String, code: Option<String>) -> OwnApproval {
    let refusal = v.get("recovery_refusal").filter(|r| r.is_object());
    let outcome = v.get("outcome").filter(|r| r.is_object());
    OwnApproval {
        status, code, expires_at: s(v, "expires_at"), reset_due_at: s(v, "reset_due_at"),
        recovery: v.get("recovery").and_then(Value::as_bool) == Some(true), approval_method: s(v, "approval_method"),
        nonce_b64: s(v, "nonce_b64"),
        flag_code: s(v, "code").filter(|c| c == "stopped_device_active"),
        refusal_code: refusal.and_then(|r| s(r, "code")).filter(|c| c == "recovery_factor_required" || c == "recovery_denied" || c == "recovery_limit"),
        denied_until: refusal.and_then(|r| s(r, "denied_until")).or_else(|| outcome.and_then(|o| s(o, "denied_until"))),
    }
}

/// A request from another device waiting for this phone's vouch.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PendingDevice {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub identity_key_pub_b64: String,
    /// The six digits, derived LOCALLY from the key and nonce the server relayed.
    pub code: String,
    pub requested_at: Option<String>,
    pub expires_at: Option<String>,
    /// A cooling-off reset is scheduled (24 h): "A device reset was requested — Cancel reset".
    pub reset_due_at: Option<String>,
    /// This request is an account RECOVERY (an authenticator sign-in that waits, `reset_due_at` = when it completes): word it as
    /// "Someone is recovering your account", not as a new-device request.
    pub recovery: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnApproval {
    /// pending | approved | denied | expired | revoked | none
    pub status: String,
    pub code: Option<String>,
    pub expires_at: Option<String>,
    pub reset_due_at: Option<String>,
    /// The waiting request is a recovery (see `PendingDevice::recovery`).
    pub recovery: bool,
    /// On `approved`: how (`device`, `link_ble`, `link_lan`, `passkey`, `recovery_wait`, `recovery_idle`, `reset`, ...).
    pub approval_method: Option<String>,
    /// The request's own nonce (`pending` answers carry it): the proof for `POST /devices/:id/outcome` once the session is gone (server v12).
    pub nonce_b64: Option<String>,
    /// v12 `code` on a `pending` answer: `stopped_device_active` = an approved device was used during the wait, which stopped the recovery.
    pub flag_code: Option<String>,
    /// v12 `recovery_refusal.code` on a `pending` answer: what `reset-request` would refuse with (`recovery_factor_required` | `recovery_denied`).
    pub refusal_code: Option<String>,
    /// v12 `recovery_refusal.denied_until` / `outcome.denied_until` (ISO): when a denied account may start a new authenticator recovery.
    pub denied_until: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecisionOutcome { Done, Rejected { code: Option<String>, message: String } }

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnAlertRow {
    pub device_id: String,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    /// new | rejected_still_listed | key_changed
    pub kind: String,
    pub first_seen_ms: i64,
    pub gone: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OwnDeviceReport {
    pub alerts: Vec<OwnAlertRow>,
    pub self_key_mismatch: bool,
    /// Names of the devices of the one-time "these are your devices" review.
    pub unreviewed_baseline: Vec<OwnAlertRow>,
    /// May "your code" be shown? (false while any listed device is unconfirmed)
    pub code_may_be_shown: bool,
    /// ok | unconfirmed | own_key_changed | self_missing | self_key_mismatch | unknown
    pub verdict: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StaleDevice {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub last_active_on: Option<String>,
    pub tier: String,
    pub auto_remove_on: Option<String>,
}

fn kind_str(k: AlertKind) -> &'static str {
    match k { AlertKind::New => "new", AlertKind::RejectedStillListed => "rejected_still_listed", AlertKind::KeyChanged => "key_changed" }
}

/// Desktop `parseDeviceLinkedEvent`: the `device:linked` payload re-serialised with ONLY the
/// three fields the notice shows (hostile input is length-capped and stripped of control
/// characters), or `None` when a field is missing or not a string. The labels are what the NEW
/// device claimed about itself, so the UI says "reported as".
pub fn device_linked_json(d: &Value) -> Option<String> {
    let f = |k: &str, max: usize| -> Option<String> {
        let v = d.get(k)?.as_str()?;
        Some(v.chars().filter(|c| !c.is_control()).take(max).collect())
    };
    f("approved_by_device_id", 64)?;
    Some(json!({ "approved_by_device_name": f("approved_by_device_name", 80)?, "device_label": f("device_label", 80)?, "linked_at": f("linked_at", 40)? }).to_string())
}

impl Engine {
    // ── approver side (A13/A14) ──────────────────────────────────────────────

    pub async fn pending_devices(&self) -> Result<Vec<PendingDevice>> {
        let user = self.user_id().ok_or_else(|| st("not signed in"))?;
        let v: Value = self.api.request(Method::GET, "/devices/pending", None::<&()>, true).await?;
        Ok(v.as_array().into_iter().flatten().filter_map(|d| {
            let key = s(d, "identity_key_pub_b64")?;
            let nonce = s(d, "nonce_b64")?;
            Some(PendingDevice {
                device_id: s(d, "device_id")?, device_name: s(d, "device_name").unwrap_or_else(|| "Unknown device".into()),
                platform: s(d, "platform").unwrap_or_default(), code: lk::derive_approval_code(&user, &key, &nonce), identity_key_pub_b64: key,
                requested_at: s(d, "requested_at"), expires_at: s(d, "expires_at"), reset_due_at: s(d, "reset_due_at"),
                recovery: d.get("recovery").and_then(Value::as_bool) == Some(true),
            })
        }).collect())
    }

    pub(crate) fn sign_decision(&self, pending: &PendingDevice, approve: bool) -> Result<(String, i64)> {
        let user = self.user_id().ok_or_else(|| st("not signed in"))?;
        let me = self.device_id().ok_or_else(|| st("no device"))?;
        let ts = now_ms().div_euclid(1000);
        let msg = lk::approval_decision_message(&user, &me, &pending.device_id, &pending.identity_key_pub_b64, approve, ts);
        Ok((cl_crypto::encoding::b64(&cl_crypto::keys::sign(&self.identity()?, msg.as_bytes())), ts))
    }

    async fn decision_call(&self, path: String, body: Value) -> Result<DecisionOutcome> {
        match self.api.request::<Value>(Method::POST, &path, Some(&body), true).await {
            Ok(_) => { self.emit(EngineEvent::OwnDataChanged(SLOT.into())); Ok(DecisionOutcome::Done) }
            Err(cl_net::NetError::Api { status, message, code, .. }) if (400..500).contains(&status) && status != 401 => Ok(DecisionOutcome::Rejected { code, message }),
            Err(e) => Err(e.into()),
        }
    }

    /// The person typed the six digits the NEW device shows. Compared with the locally derived
    /// code first (a relayed-key substitution makes them differ); then signed and sent.
    pub async fn approve_pending_device(&self, device_id: &str, typed_code: &str) -> Result<DecisionOutcome> {
        let typed: String = typed_code.chars().filter(char::is_ascii_digit).take(6).collect();
        let p = self.pending_devices().await?.into_iter().find(|p| p.device_id == device_id).ok_or_else(|| st("That request is no longer pending."))?;
        if typed != p.code {
            return Ok(DecisionOutcome::Rejected { code: Some("code_mismatch".into()), message: "That code doesn't match the one on the new device.".into() });
        }
        let (sig, ts) = self.sign_decision(&p, true)?;
        self.decision_call(format!("/devices/{device_id}/approve"), json!({ "code": typed, "approver_sig_b64": sig, "approver_ts": ts })).await
    }

    /// "Not me": a signed deny.
    pub async fn deny_pending_device(&self, device_id: &str) -> Result<DecisionOutcome> {
        let p = self.pending_devices().await?.into_iter().find(|p| p.device_id == device_id).ok_or_else(|| st("That request is no longer pending."))?;
        let (sig, ts) = self.sign_decision(&p, false)?;
        self.decision_call(format!("/devices/{device_id}/deny"), json!({ "approver_sig_b64": sig, "approver_ts": ts })).await
    }

    /// "Cancel reset" on the reset banner (signed `deny`, same body).
    pub async fn cancel_device_reset(&self, device_id: &str) -> Result<DecisionOutcome> {
        let p = self.pending_devices().await?.into_iter().find(|p| p.device_id == device_id).ok_or_else(|| st("That request is no longer pending."))?;
        let (sig, ts) = self.sign_decision(&p, false)?;
        self.decision_call(format!("/devices/{device_id}/cancel-reset"), json!({ "approver_sig_b64": sig, "approver_ts": ts })).await
    }

    // ── the waiting device (A12) ─────────────────────────────────────────────

    /// This install registered but is not approved yet (`DEVICE_APPROVAL_REQUIRED=enforce`).
    pub fn device_awaits_approval(&self) -> bool {
        self.meta("device_pending").ok().flatten().as_deref() == Some("1")
    }

    /// Poll our own request; on `approved` finish the registration (key bundle upload).
    pub async fn own_approval_poll(&self) -> Result<OwnApproval> {
        let (Some(me), Some(user)) = (self.device_id(), self.user_id()) else { return Ok(OwnApproval { status: "none".into(), ..Default::default() }) };
        let v: Value = self.api.request(Method::GET, &format!("/devices/{me}/approval"), None::<&()>, true).await?;
        let status = s(&v, "status").unwrap_or_else(|| "pending".into());
        if status == "approved" && self.device_awaits_approval() {
            repo::meta_delete(self.store.lock().unwrap().conn(), "device_pending")?;
            self.ensure_device().await?;
        }
        let code = match (s(&v, "nonce_b64"), self.identity_pub_b64().ok()) {
            (Some(n), Some(k)) if status == "pending" => Some(lk::derive_approval_code(&user, &k, &n)),
            _ => None,
        };
        Ok(own_approval_of(&v, status, code))
    }

    /// v12: how a request ended once its session is gone (a Deny revokes the waiting device's session, so its poll answers 401). Unauthenticated;
    /// the proof is the device id and the request's nonce. `None` = the server's uniform 404 (`outcome_unavailable`, or an older server).
    pub async fn own_request_outcome(&self, device_id: &str, nonce_b64: &str) -> Result<Option<Value>> {
        match self.api.request::<Value>(Method::POST, &format!("/devices/{device_id}/outcome"), Some(&json!({ "nonce_b64": nonce_b64 })), false).await {
            Ok(v) => Ok(Some(v)),
            Err(cl_net::NetError::Api { status: 404, .. }) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// v12: withdraw this device's own pending request (not a Deny: no cooldown). `Ok(false)` = nothing to cancel (404: finished, not ours, or an
    /// older server); `Err` with 409 `device_already_approved` = it was approved meanwhile.
    pub async fn cancel_own_pending(&self) -> Result<bool> {
        let me = self.device_id().ok_or_else(|| st("no device"))?;
        match self.api.request::<Value>(Method::POST, &format!("/devices/{me}/cancel-pending"), None::<&()>, true).await {
            Ok(_) => Ok(true),
            Err(cl_net::NetError::Api { status: 404, .. }) => Ok(false),
            Err(e) => Err(e.into()),
        }
    }

    /// "All my other devices are lost": schedule the 24 h cooling-off reset.
    pub async fn request_device_reset(&self) -> Result<Option<String>> {
        let me = self.device_id().ok_or_else(|| st("no device"))?;
        let v: Value = self.api.request(Method::POST, &format!("/devices/{me}/reset-request"), Some(&json!({})), true).await?;
        Ok(s(&v, "reset_due_at"))
    }

    // ── own-device alarm (E3 / BN-8, ghost-device ledger) ────────────────────

    fn load_ledger(&self) -> Option<Ledger> {
        self.meta(LEDGER_KEY).ok().flatten().and_then(|j| serde_json::from_str(&j).ok())
    }
    fn save_ledger(&self, l: &Ledger) -> Result<()> {
        repo::meta_set(self.store.lock().unwrap().conn(), LEDGER_KEY, &serde_json::to_string(l).unwrap_or_default())?;
        Ok(())
    }
    fn self_id(&self) -> Result<SelfId> {
        Ok(SelfId { device_id: self.device_id().ok_or_else(|| st("no device"))?, pub_b64: self.identity_pub_b64()? })
    }
    fn latest_rows(&self) -> Vec<Listed> {
        self.meta(LATEST_KEY).ok().flatten().and_then(|j| serde_json::from_str::<Vec<(String, String)>>(&j).ok()).unwrap_or_default()
            .into_iter().map(|(d, p)| Listed { device_id: d, pub_b64: p }).collect()
    }

    /// Read the account's own device listing, fold it into the ledger (TOFU baseline on the first
    /// COMPLETE listing), and return what to show. Run on boot, on resume and on `device:*` events.
    pub async fn own_device_check(&self) -> Result<OwnDeviceReport> {
        let me = self.self_id()?;
        let user = self.user_id().ok_or_else(|| st("not signed in"))?;
        let v: Value = self.api.request(Method::GET, &format!("/keys/identity_keys?user_id={user}"), None::<&()>, true).await?;
        let rows: Vec<Listed> = v.as_array().into_iter().flatten().filter_map(|d| {
            Some(Listed { device_id: s(d, "device_id")?, pub_b64: s(d, "identity_pub_b64").or_else(|| s(d, "identity_key_pub_b64"))? })
        }).collect();
        let cur = self.load_ledger();
        if let Some(next) = ol::apply_observation(cur.as_ref(), &me, &rows, true, now_ms()) {
            if cur.as_ref() != Some(&next) { self.save_ledger(&next)?; self.emit(EngineEvent::OwnDataChanged(SLOT.into())); }
        }
        let pairs: Vec<(String, String)> = rows.iter().map(|r| (r.device_id.clone(), r.pub_b64.clone())).collect();
        repo::meta_set(self.store.lock().unwrap().conn(), LATEST_KEY, &serde_json::to_string(&pairs).unwrap_or_default())?;
        self.own_device_report().await
    }

    /// The report from what is stored (names come from `/devices`, best effort).
    pub async fn own_device_report(&self) -> Result<OwnDeviceReport> {
        let me = self.self_id()?;
        let ledger = self.load_ledger();
        let rows = self.latest_rows();
        let d = ol::derive(ledger.as_ref(), &me, &rows);
        let names = self.devices().await.unwrap_or_default();
        let row = |a: &Alert| {
            let n = names.iter().find(|n| n.device_id == a.device_id);
            OwnAlertRow { device_id: a.device_id.clone(), device_name: n.map(|n| n.device_name.clone()), platform: n.map(|n| n.platform.clone()),
                kind: kind_str(a.kind).into(), first_seen_ms: a.first_seen, gone: a.gone }
        };
        let verdict = if ledger.is_none() { "unknown" } else { match ol::assess(ledger.as_ref(), &rows, &me) {
            ol::SetVerdict::Ok => "ok", ol::SetVerdict::Unconfirmed => "unconfirmed", ol::SetVerdict::OwnKeyChanged => "own_key_changed",
            ol::SetVerdict::SelfMissing => "self_missing", ol::SetVerdict::SelfKeyMismatch => "self_key_mismatch" } };
        Ok(OwnDeviceReport {
            alerts: d.alerts.iter().map(row).collect(),
            self_key_mismatch: d.self_key_mismatch,
            unreviewed_baseline: d.unreviewed_baseline.iter().map(|id| {
                let n = names.iter().find(|n| &n.device_id == id);
                OwnAlertRow { device_id: id.clone(), device_name: n.map(|n| n.device_name.clone()), platform: n.map(|n| n.platform.clone()), kind: "baseline".into(), first_seen_ms: 0, gone: false }
            }).collect(),
            code_may_be_shown: verdict == "ok",
            verdict: verdict.into(),
        })
    }

    /// "This was me".
    pub fn own_device_confirm(&self, device_id: &str) -> Result<()> {
        let (l, rows) = (self.load_ledger().ok_or_else(|| st("No device list yet."))?, self.latest_rows());
        let pub_b64 = rows.iter().find(|r| r.device_id == device_id).map(|r| r.pub_b64.clone()).or_else(|| l.devices.get(device_id).map(|r| r.pub_b64.clone())).unwrap_or_default();
        self.save_ledger(&ol::confirm(&l, device_id, &pub_b64, now_ms()))?;
        self.emit(EngineEvent::OwnDataChanged(SLOT.into()));
        Ok(())
    }

    /// "Not me — remove it": remember the rejection and sign the device out server-side.
    pub async fn own_device_reject(&self, device_id: &str) -> Result<()> {
        let (l, rows) = (self.load_ledger().ok_or_else(|| st("No device list yet."))?, self.latest_rows());
        let pub_b64 = rows.iter().find(|r| r.device_id == device_id).map(|r| r.pub_b64.clone()).unwrap_or_default();
        self.save_ledger(&ol::reject(&l, device_id, &pub_b64, now_ms()))?;
        self.emit(EngineEvent::OwnDataChanged(SLOT.into()));
        self.revoke_device(device_id).await
    }

    /// "Looks right" on the one-time baseline review.
    pub fn own_devices_reviewed(&self) -> Result<()> {
        if let Some(l) = self.load_ledger() { self.save_ledger(&ol::mark_reviewed(&l))?; self.emit(EngineEvent::OwnDataChanged(SLOT.into())); }
        Ok(())
    }

    // ── stale devices (E4) ───────────────────────────────────────────────────

    /// Devices whose 30 / 180 day prompt is due (excluding this one), oldest tier first.
    pub async fn stale_devices_due(&self) -> Result<Vec<StaleDevice>> {
        let me = self.device_id().unwrap_or_default();
        let v: Value = self.api.request(Method::GET, "/devices", None::<&()>, true).await?;
        let mut out: Vec<StaleDevice> = v.as_array().into_iter().flatten().filter_map(|d| {
            let tier = s(d, "stale_tier").filter(|t| t == "30d" || t == "180d")?;
            if d.get("stale_prompt_due").and_then(Value::as_bool) != Some(true) || s(d, "device_id")? == me { return None; }
            Some(StaleDevice { device_id: s(d, "device_id")?, device_name: s(d, "device_name").unwrap_or_default(), platform: s(d, "platform").unwrap_or_default(),
                last_active_on: s(d, "last_active_on"), tier, auto_remove_on: s(d, "auto_remove_on") })
        }).collect();
        out.sort_by(|a, b| (b.tier == "180d").cmp(&(a.tier == "180d")).then(a.last_active_on.cmp(&b.last_active_on)).then(a.device_name.cmp(&b.device_name)));
        Ok(out)
    }

    /// "Keep": the server records the answer per device so the prompt waits for the next tier.
    pub async fn stale_keep(&self, devices: Vec<(String, String)>) -> Result<()> {
        if devices.is_empty() { return Ok(()); }
        let ds: Vec<Value> = devices.into_iter().map(|(id, tier)| json!({ "device_id": id, "tier": tier })).collect();
        let _: Value = self.api.request(Method::POST, "/devices/stale-dismiss", Some(&json!({ "dismissals": ds })), true).await?;
        Ok(())
    }
}

#[cfg(test)]
mod linked_tests {
    use super::*;

    #[test]
    fn a_device_linked_notice_keeps_three_capped_clean_fields() {
        let j = device_linked_json(&json!({
            "approved_by_device_id": "d1", "approved_by_device_name": "Dawson\u{7}'s phone", "device_label": "x".repeat(200),
            "linked_at": "2026-11-16T10:00:00Z", "extra": "dropped",
        })).unwrap();
        let v: Value = serde_json::from_str(&j).unwrap();
        assert_eq!(v["approved_by_device_name"], "Dawson's phone");
        assert_eq!(v["device_label"].as_str().unwrap().len(), 80);
        assert_eq!(v["linked_at"], "2026-11-16T10:00:00Z");
        assert!(v.get("extra").is_none() && v.get("approved_by_device_id").is_none());
    }

    #[test]
    fn a_device_linked_notice_with_a_missing_or_non_string_field_is_dropped() {
        assert!(device_linked_json(&json!({ "approved_by_device_id": "d", "approved_by_device_name": "a", "device_label": "b" })).is_none());
        assert!(device_linked_json(&json!({ "approved_by_device_id": "d", "approved_by_device_name": 1, "device_label": "b", "linked_at": "t" })).is_none());
        assert!(device_linked_json(&json!("nope")).is_none());
    }
}
