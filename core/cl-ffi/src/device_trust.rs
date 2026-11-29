//! FFI for the device-trust lane (docs/handoff/device-trust.md): QR sign-in / device linking (both
//! halves), device approval, the own-device alarm and the stale-device prompt. Logic is in
//! `cl_sync::{link, device_trust, own_ledger}`. A change to the alarm / pending list arrives as
//! `OwnDataChanged { slot: "device_trust" }`.
use cl_sync::device_trust as dt;
use cl_sync::link as lk;

use super::{join, ClEngine, ClError};

#[derive(uniffi::Record)]
pub struct ShownLinkFfi {
    pub link_id: String,
    pub qr_text: Option<String>,
    pub fingerprint: String,
    pub code: Option<String>,
    pub expires_in_s: u32,
    pub via_invite: bool,
}

#[derive(uniffi::Record)]
pub struct ConfirmIdentityFfi {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub approved_by_device_name: String,
}

#[derive(uniffi::Record)]
pub struct LinkProgressFfi {
    /// waiting | scanned | approving | opening | confirm | denied | expired | error
    pub phase: String,
    pub code: Option<String>,
    pub identity: Option<ConfirmIdentityFfi>,
    pub message: Option<String>,
    pub locked: bool,
    pub expires_in_s: u32,
}

#[derive(uniffi::Record)]
pub struct ApproverPreviewFfi {
    pub link_id: String,
    pub device_label: String,
    pub platform: Option<String>,
    pub fingerprint: String,
    pub requires_code: bool,
    pub requires_2fa: bool,
    pub expires_in_s: u32,
}

/// `error_code` is the server's machine code when an approval was refused in a way the person can
/// act on (`link_code_mismatch`, `link_2fa_required`, `link_2fa_invalid`, `link_locked`, ...).
#[derive(uniffi::Record)]
pub struct DecisionFfi {
    pub ok: bool,
    pub error_code: Option<String>,
    pub message: String,
}

#[derive(uniffi::Record)]
pub struct InviteShownFfi { pub invite_id: String, pub qr_text: String, pub expires_in_s: u32 }

#[derive(uniffi::Record)]
pub struct InviteProgressFfi {
    pub state: String,
    pub device_label: Option<String>,
    pub platform: Option<String>,
    pub requires_2fa: bool,
    pub locked: bool,
    pub expires_in_s: u32,
}

#[derive(uniffi::Record)]
pub struct PendingDeviceFfi {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub code: String,
    pub requested_at: Option<String>,
    pub expires_at: Option<String>,
    pub reset_due_at: Option<String>,
    /// An account RECOVERY (an authenticator sign-in waiting to complete): word it "Someone is recovering your account"; Deny = `recovery_deny`.
    #[uniffi(default = false)]
    pub recovery: bool,
}

#[derive(uniffi::Record)]
pub struct OwnApprovalFfi {
    pub status: String, pub code: Option<String>, pub expires_at: Option<String>, pub reset_due_at: Option<String>,
    /// The waiting request is an account RECOVERY (see `RecoveryStateFfi`): added with passkeys / recovery.
    #[uniffi(default = false)]
    pub recovery: bool,
    /// On `approved`: how (`passkey`, `recovery_wait`, `device`, `link_ble`, ...).
    #[uniffi(default = None)]
    pub approval_method: Option<String>,
}

#[derive(uniffi::Record)]
pub struct OwnAlertFfi {
    pub device_id: String,
    pub device_name: Option<String>,
    pub platform: Option<String>,
    /// new | rejected_still_listed | key_changed | baseline
    pub kind: String,
    pub first_seen_ms: i64,
    pub gone: bool,
}

#[derive(uniffi::Record)]
pub struct OwnDeviceReportFfi {
    pub alerts: Vec<OwnAlertFfi>,
    pub self_key_mismatch: bool,
    pub unreviewed_baseline: Vec<OwnAlertFfi>,
    pub code_may_be_shown: bool,
    pub verdict: String,
}

#[derive(uniffi::Record)]
pub struct StaleDeviceFfi {
    pub device_id: String,
    pub device_name: String,
    pub platform: String,
    pub last_active_on: Option<String>,
    pub tier: String,
    pub auto_remove_on: Option<String>,
}

fn shown(s: lk::ShownLink) -> ShownLinkFfi {
    ShownLinkFfi { link_id: s.link_id, qr_text: s.qr_text, fingerprint: s.fingerprint, code: s.code, expires_in_s: s.expires_in_s, via_invite: s.via_invite }
}

fn alert(a: dt::OwnAlertRow) -> OwnAlertFfi {
    OwnAlertFfi { device_id: a.device_id, device_name: a.device_name, platform: a.platform, kind: a.kind, first_seen_ms: a.first_seen_ms, gone: a.gone }
}

fn report(r: dt::OwnDeviceReport) -> OwnDeviceReportFfi {
    OwnDeviceReportFfi { alerts: r.alerts.into_iter().map(alert).collect(), self_key_mismatch: r.self_key_mismatch,
        unreviewed_baseline: r.unreviewed_baseline.into_iter().map(alert).collect(), code_may_be_shown: r.code_may_be_shown, verdict: r.verdict }
}

fn approve_out(o: lk::ApproveOutcome) -> DecisionFfi {
    match o { lk::ApproveOutcome::Done => DecisionFfi { ok: true, error_code: None, message: String::new() },
        lk::ApproveOutcome::Rejected { code, message } => DecisionFfi { ok: false, error_code: code, message } }
}

fn decision_out(o: dt::DecisionOutcome) -> DecisionFfi {
    match o { dt::DecisionOutcome::Done => DecisionFfi { ok: true, error_code: None, message: String::new() },
        dt::DecisionOutcome::Rejected { code, message } => DecisionFfi { ok: false, error_code: code, message } }
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    // ── new device ───────────────────────────────────────────────────────────
    pub async fn link_begin_show_qr(&self) -> Result<ShownLinkFfi, ClError> {
        let e = self.engine.clone();
        Ok(shown(self.rt.spawn(async move { e.link_begin_show_qr().await }).await.map_err(join)??))
    }

    pub async fn link_join_invite(&self, qr_text: String) -> Result<ShownLinkFfi, ClError> {
        let e = self.engine.clone();
        Ok(shown(self.rt.spawn(async move { e.link_join_invite(&qr_text).await }).await.map_err(join)??))
    }

    pub async fn link_poll(&self) -> Result<LinkProgressFfi, ClError> {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.link_poll().await }).await.map_err(join)??;
        Ok(LinkProgressFfi { phase: p.phase, code: p.code, message: p.message, locked: p.locked, expires_in_s: p.expires_in_s,
            identity: p.identity.map(|i| ConfirmIdentityFfi { user_id: i.user_id, username: i.username, discriminator: i.discriminator, approved_by_device_name: i.approved_by_device_name }) })
    }

    pub async fn link_confirm(&self) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.link_confirm().await }).await.map_err(join)??)
    }

    // ── approver ─────────────────────────────────────────────────────────────
    pub async fn link_scan(&self, qr_text: String) -> Result<ApproverPreviewFfi, ClError> {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.link_scan(&qr_text).await }).await.map_err(join)??;
        Ok(ApproverPreviewFfi { link_id: p.link_id, device_label: p.device_label, platform: p.platform, fingerprint: p.fingerprint,
            requires_code: p.requires_code, requires_2fa: p.requires_2fa, expires_in_s: p.expires_in_s })
    }

    pub async fn link_approve(&self, link_id: String, code: Option<String>, totp: Option<String>, backup: Option<String>) -> Result<DecisionFfi, ClError> {
        let e = self.engine.clone();
        Ok(approve_out(self.rt.spawn(async move { e.link_approve(&link_id, code, totp, backup).await }).await.map_err(join)??))
    }

    pub async fn link_deny(&self, link_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.link_deny(&link_id).await }).await.map_err(join)??)
    }

    pub async fn invite_create(&self) -> Result<InviteShownFfi, ClError> {
        let e = self.engine.clone();
        let i = self.rt.spawn(async move { e.invite_create().await }).await.map_err(join)??;
        Ok(InviteShownFfi { invite_id: i.invite_id, qr_text: i.qr_text, expires_in_s: i.expires_in_s })
    }

    pub async fn invite_poll(&self, invite_id: String) -> Result<InviteProgressFfi, ClError> {
        let e = self.engine.clone();
        let p = self.rt.spawn(async move { e.invite_poll(&invite_id).await }).await.map_err(join)??;
        Ok(InviteProgressFfi { state: p.state, device_label: p.device_label, platform: p.platform, requires_2fa: p.requires_2fa, locked: p.locked, expires_in_s: p.expires_in_s })
    }

    // ── device approval ──────────────────────────────────────────────────────
    pub async fn pending_devices(&self) -> Result<Vec<PendingDeviceFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.pending_devices().await }).await.map_err(join)??;
        Ok(v.into_iter().map(|d| PendingDeviceFfi { device_id: d.device_id, device_name: d.device_name, platform: d.platform, code: d.code,
            requested_at: d.requested_at, expires_at: d.expires_at, reset_due_at: d.reset_due_at, recovery: d.recovery }).collect())
    }

    pub async fn approve_pending_device(&self, device_id: String, typed_code: String) -> Result<DecisionFfi, ClError> {
        let e = self.engine.clone();
        Ok(decision_out(self.rt.spawn(async move { e.approve_pending_device(&device_id, &typed_code).await }).await.map_err(join)??))
    }

    pub async fn deny_pending_device(&self, device_id: String) -> Result<DecisionFfi, ClError> {
        let e = self.engine.clone();
        Ok(decision_out(self.rt.spawn(async move { e.deny_pending_device(&device_id).await }).await.map_err(join)??))
    }

    pub async fn cancel_device_reset(&self, device_id: String) -> Result<DecisionFfi, ClError> {
        let e = self.engine.clone();
        Ok(decision_out(self.rt.spawn(async move { e.cancel_device_reset(&device_id).await }).await.map_err(join)??))
    }

    pub async fn own_approval_poll(&self) -> Result<OwnApprovalFfi, ClError> {
        let e = self.engine.clone();
        let a = self.rt.spawn(async move { e.own_approval_poll().await }).await.map_err(join)??;
        Ok(OwnApprovalFfi { status: a.status, code: a.code, expires_at: a.expires_at, reset_due_at: a.reset_due_at, recovery: a.recovery, approval_method: a.approval_method })
    }

    pub async fn request_device_reset(&self) -> Result<Option<String>, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.request_device_reset().await }).await.map_err(join)??)
    }

    // ── own-device alarm ─────────────────────────────────────────────────────
    pub async fn own_device_check(&self) -> Result<OwnDeviceReportFfi, ClError> {
        let e = self.engine.clone();
        Ok(report(self.rt.spawn(async move { e.own_device_check().await }).await.map_err(join)??))
    }

    pub async fn own_device_report(&self) -> Result<OwnDeviceReportFfi, ClError> {
        let e = self.engine.clone();
        Ok(report(self.rt.spawn(async move { e.own_device_report().await }).await.map_err(join)??))
    }

    pub async fn own_device_reject(&self, device_id: String) -> Result<(), ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.own_device_reject(&device_id).await }).await.map_err(join)??)
    }

    // ── stale devices ────────────────────────────────────────────────────────
    pub async fn stale_devices_due(&self) -> Result<Vec<StaleDeviceFfi>, ClError> {
        let e = self.engine.clone();
        let v = self.rt.spawn(async move { e.stale_devices_due().await }).await.map_err(join)??;
        Ok(v.into_iter().map(|d| StaleDeviceFfi { device_id: d.device_id, device_name: d.device_name, platform: d.platform,
            last_active_on: d.last_active_on, tier: d.tier, auto_remove_on: d.auto_remove_on }).collect())
    }

    /// "Keep": pairs of (device id, tier `30d` | `180d`).
    pub async fn stale_keep(&self, device_ids: Vec<String>, tiers: Vec<String>) -> Result<(), ClError> {
        let e = self.engine.clone();
        let pairs = device_ids.into_iter().zip(tiers).collect();
        Ok(self.rt.spawn(async move { e.stale_keep(pairs).await }).await.map_err(join)??)
    }
}

#[uniffi::export]
impl ClEngine {
    /// Drops the attempt. When the claim already minted a session that the person refused or backed out of, that session is ended on the server too.
    pub fn link_cancel(&self) {
        let minted = self.engine.link_minted_refresh();
        self.engine.link_cancel();
        if let Some(r) = minted { let e = self.engine.clone(); self.rt.spawn(async move { e.link_revoke(&r).await; }); }
    }
    pub fn device_awaits_approval(&self) -> bool { self.engine.device_awaits_approval() }
    pub fn own_device_confirm(&self, device_id: String) -> Result<(), ClError> { Ok(self.engine.own_device_confirm(&device_id)?) }
    pub fn own_devices_reviewed(&self) -> Result<(), ClError> { Ok(self.engine.own_devices_reviewed()?) }
}
