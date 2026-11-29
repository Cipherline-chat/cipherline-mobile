//! FFI for proximity sign-in and local-network transfer (docs/handoff/near-sync.md). The state machine and every rule live in
//! `cl_sync::near`; this file only carries it across the boundary.
//!
//! * The platform implements [`NearPlatformFfi`] (radios, interfaces, biometric) and [`NearListener`] (state changes); both are
//!   registered once at app start.
//! * A session is started with one `near_*` call and observed through `NearListener::on_state` (or polled with `near_state`).
//! * There is no call that approves without a verified proof: `near_approve` only acts on a session that is waiting on the approval
//!   sheet, and the core refuses to sign unless the proximity proof exists.
use std::net::IpAddr;
use std::sync::Arc;

use cl_sync::near as nr;

use super::{ClEngine, ClError};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BleAdapterFfi {
    /// Say this while the permission dialog is up (the core waits 3 s, then falls through).
    Unknown,
    Usable,
    /// Bluetooth is switched off.
    Off,
    /// The permission was refused and the app can ask again (Android: `shouldShowRequestPermissionRationale`, or the first refusal). Pop-up action: "Allow".
    Denied,
    /// The permission was refused and the system will not ask again (iOS `CBManager.authorization == .denied` / `.restricted`: always; Android: denied
    /// twice / "don't ask again"). Pop-up action: "Open Settings". Added with the permission pop-up.
    DeniedPermanently,
    /// No Bluetooth LE hardware, or the OS blocks it for this app. Not fixable: the local network is used.
    Unsupported,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BioOutcomeFfi { Passed, Failed, Cancelled }

/// One address of one network interface. `addr` is an IP literal. Leave out loopback, VPN / tunnel and cellular interfaces.
#[derive(uniffi::Record, Clone, Debug)]
pub struct NetIfaceFfi {
    pub index: u32,
    pub name: String,
    pub addr: String,
    pub prefix_len: u8,
}

/// What this device can do. `phone`: a phone (it listens on the local network when the other side is not a phone). `os`: `ios` |
/// `android` | `windows` | `mac` | `linux` | `other`.
#[derive(uniffi::Record, Clone, Debug)]
pub struct NearCapsFfi {
    pub phone: bool,
    pub os: String,
    pub ble_adv: bool,
    pub ble_scan: bool,
    pub lan_listen: bool,
    pub lan_dial: bool,
    /// Linux desktops only: run Bluetooth and local network together.
    pub concurrent: bool,
}

/// Everything the core asks of the platform. Quick, non-blocking calls; answers come back through `near_ble_seen` and
/// `near_biometric_result`.
#[uniffi::export(with_foreign)]
pub trait NearPlatformFfi: Send + Sync {
    fn ble_adapter(&self) -> BleAdapterFfi;
    /// Advertise exactly this one 128-bit service UUID: not connectable, no local name, foreground only. Stopped by `ble_advertise_stop`.
    fn ble_advertise_start(&self, uuid: String);
    fn ble_advertise_stop(&self);
    /// Scan for 128-bit service UUIDs and call `near_ble_seen(uuid)` for every one seen (all of them; the core filters).
    fn ble_scan_start(&self);
    fn ble_scan_stop(&self);
    fn interfaces(&self) -> Vec<NetIfaceFfi>;
    /// Show the biometric (or device PIN / password) gate; answer with `near_biometric_result(request_id, ..)`.
    fn request_biometric(&self, request_id: String, reason: String);
}

#[uniffi::export(with_foreign)]
pub trait NearListener: Send + Sync {
    fn on_state(&self, state: NearStateFfi);
}

struct PlatformBridge(Arc<dyn NearPlatformFfi>);

impl nr::NearPlatform for PlatformBridge {
    fn ble_adapter(&self) -> nr::BleAdapter {
        match self.0.ble_adapter() {
            BleAdapterFfi::Unknown => nr::BleAdapter::Unknown, BleAdapterFfi::Usable => nr::BleAdapter::Usable, BleAdapterFfi::Off => nr::BleAdapter::Off,
            BleAdapterFfi::Denied => nr::BleAdapter::Denied, BleAdapterFfi::DeniedPermanently => nr::BleAdapter::DeniedPermanently, BleAdapterFfi::Unsupported => nr::BleAdapter::Unsupported,
        }
    }
    fn ble_advertise_start(&self, uuid: &str) { self.0.ble_advertise_start(uuid.to_owned()) }
    fn ble_advertise_stop(&self) { self.0.ble_advertise_stop() }
    fn ble_scan_start(&self) { self.0.ble_scan_start() }
    fn ble_scan_stop(&self) { self.0.ble_scan_stop() }
    fn interfaces(&self) -> Vec<nr::NetIface> {
        self.0.interfaces().into_iter().filter_map(|i| Some(nr::NetIface { index: i.index, name: i.name, addr: i.addr.parse::<IpAddr>().ok()?, prefix_len: i.prefix_len })).collect()
    }
    fn request_biometric(&self, request_id: &str, reason: &str) { self.0.request_biometric(request_id.to_owned(), reason.to_owned()) }
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct ShownCodeFfi {
    /// Render LOCALLY as a QR (changes every 30 s).
    pub qr_text: Option<String>,
    /// `XXXX-XXXX`; show as `XXXX·XXXX`. Changes when the session is re-opened.
    pub typed_code: Option<String>,
    pub expires_in_s: u32,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct TransferOfferFfi {
    /// Security round (F3): `false` = the proof was the local network ("same network", NOT "nearby"), so the approval is APPROVE ONLY: drop the
    /// "Approve and transfer history" choice and do not send `transfer: true` (the core would ignore it). History then moves afterwards through
    /// Settings, from a device that is already signed in. `true` only after a Bluetooth proof.
    #[uniffi(default = false)]
    pub history_allowed: bool,
    pub available: bool,
    pub estimating: bool,
    /// With attachments.
    pub total_bytes: u64,
    /// Without attachments.
    pub text_bytes: u64,
    pub record_count: u32,
    /// Added in round 2 (filled once `estimating` is false): history messages, distinct attachments and their bytes.
    #[uniffi(default = 0)]
    pub messages: u32,
    #[uniffi(default = 0)]
    pub attachments: u32,
    #[uniffi(default = 0)]
    pub attachment_bytes: u64,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct TransferProgressFfi {
    pub sending: bool,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub records_done: u32,
    pub records_total: u32,
    pub reconnecting: bool,
    /// Paused on purpose (by this person or by the other device) rather than dropped (contract 11.9). Added after the first FFI.
    #[uniffi(default = false)]
    pub paused: bool,
}

/// Something the person has to fix for the proximity check to work: the pop-up "this is needed for authentication".
///
/// | `code` | `what` | `action` | pop-up |
/// |---|---|---|---|
/// | `bluetooth_denied` | `bluetooth` | `ask` | "Allow" -> request the permission again |
/// | `bluetooth_denied_permanently` | `bluetooth` | `open_settings` | "Open Settings" |
/// | `bluetooth_off` | `bluetooth` | `turn_on` | Android: the system "turn on Bluetooth" request; iOS: Settings / Control Center |
/// | `bluetooth_unsupported` | `bluetooth` | `none` | informational: the local network is used |
/// | `local_network_denied` | `local_network` | `ask` | "Allow" (Android 17+, first refusal) |
/// | `local_network_denied_permanently` | `local_network` | `open_settings` | "Open Settings" (iOS) |
/// | `local_network_firewall` | `local_network` | `none` | desktop firewall: informational |
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq, Eq)]
pub struct NearNeedFfi {
    pub what: String,
    pub code: String,
    pub action: String,
}

fn need_out(n: nr::Need) -> NearNeedFfi { NearNeedFfi { what: n.what.into(), code: n.code.into(), action: n.action.into() } }

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct NearIdentityFfi {
    pub user_id: String,
    pub username: String,
    pub discriminator: Option<u32>,
    pub approved_by_device_name: String,
}

/// The whole observable state of the one active session, flat so both platforms render from one shape.
///
/// `phase`: idle | creating_session | showing_code | scanning | peer_connected | negotiating | proving_ble | proving_lan |
/// proof_verified | awaiting_approval | approving | approved | transferring | transfer_paused | done | refused | expired | cancelled | failed.
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct NearStateFfi {
    pub phase: String,
    /// `none` | `new_device` | `approver` | `own_sender` | `own_receiver`.
    pub role: String,
    pub rev: u64,
    pub code: Option<ShownCodeFfi>,
    /// The other device, named by what IT says inside the sealed channel.
    pub peer_label: Option<String>,
    pub peer_platform: Option<String>,
    /// The proof being tried now: `bluetooth` | `wifi`.
    pub checking: Option<String>,
    /// `bluetooth_off` | `bluetooth_denied` | `bluetooth_unavailable` | `same_network` | `move_closer`.
    pub hint: Option<String>,
    /// How proximity was proven: `bluetooth` | `wifi`.
    pub proven: Option<String>,
    pub offer: Option<TransferOfferFfi>,
    pub biometric_pending: bool,
    pub identity: Option<NearIdentityFfi>,
    pub transfer: Option<TransferProgressFfi>,
    /// `no_proximity` | `denied` | `locked` | `expired` | `not_my_account` | `biometric_failed`.
    pub refusal: Option<String>,
    pub ble_cause: Option<String>,
    pub lan_cause: Option<String>,
    /// Verified records are held after a stopped transfer: offer "Keep what arrived" (`near_keep_partial`).
    pub partial: Option<TransferProgressFfi>,
    /// On `failed`: `near_disabled` (fall back to the classic sign-in) | `session_gone` | `network` | `timeout` | `bad_code` | `no_answer` |
    /// `already_scanning` | `near_code_unknown` | `near_locked` | `storage` | `apply` | ...
    pub failure: Option<String>,
    /// A plain sentence for the person, or a note code (`biometric_failed`, `transfer_unavailable`, `transfer_interrupted`).
    pub message: Option<String>,
    pub done_messages: Option<u32>,
    pub done_conversations: Option<u32>,
    pub done_no_history: Option<bool>,
    /// While `phase == "transfer_paused"`: `me` | `peer` when somebody paused on purpose; absent = the connection dropped and it is
    /// reconnecting (interrupted). Added after the first FFI.
    #[uniffi(default = None)]
    pub paused: Option<String>,
    /// What the person has to fix (permission denied, Bluetooth off, local network denied) while the check WAITS for the fix (`phase` `proving_ble` /
    /// `proving_lan`; the check goes on by itself when the platform reports the fix) and on the `no_proximity` refusal screen. Empty = nothing is wrong.
    /// Added with the permission pop-up.
    #[uniffi(default = [])]
    pub needs: Vec<NearNeedFfi>,
}

fn prog(t: nr::TransferProgress) -> TransferProgressFfi {
    TransferProgressFfi { sending: t.sending, bytes_done: t.bytes_done, bytes_total: t.bytes_total, records_done: t.records_done, records_total: t.records_total, reconnecting: t.reconnecting, paused: t.paused }
}

pub(crate) fn state_ffi(s: nr::NearState) -> NearStateFfi {
    let role = match s.role { nr::Role::None => "none", nr::Role::NewDevice => "new_device", nr::Role::Approver => "approver", nr::Role::OwnSender => "own_sender", nr::Role::OwnReceiver => "own_receiver" };
    NearStateFfi {
        phase: s.phase.as_str().into(), role: role.into(), rev: s.rev,
        code: s.code.map(|c| ShownCodeFfi { qr_text: c.qr_text, typed_code: c.typed_code, expires_in_s: c.expires_in_s }),
        peer_label: s.peer.as_ref().map(|p| p.label.clone()), peer_platform: s.peer.and_then(|p| p.platform),
        checking: s.checking.map(|p| p.as_str().into()), hint: s.hint.map(|h| h.as_str().into()), proven: s.proven.map(|p| p.as_str().into()),
        offer: s.offer.map(|o| TransferOfferFfi { history_allowed: o.history_allowed, available: o.available, estimating: o.estimating, total_bytes: o.total_bytes, text_bytes: o.text_bytes, record_count: o.record_count, messages: o.messages, attachments: o.attachments, attachment_bytes: o.attachment_bytes }),
        biometric_pending: s.biometric_pending,
        identity: s.identity.map(|i| NearIdentityFfi { user_id: i.user_id, username: i.username, discriminator: i.discriminator, approved_by_device_name: i.approved_by_device_name }),
        transfer: s.transfer.map(prog), refusal: s.refusal.map(|r| r.as_str().into()), ble_cause: s.ble_cause, lan_cause: s.lan_cause,
        partial: s.partial.map(prog), failure: s.failure, message: s.message,
        done_messages: s.done.as_ref().map(|d| d.messages), done_conversations: s.done.as_ref().map(|d| d.conversations), done_no_history: s.done.map(|d| d.no_history),
        paused: s.paused.map(|p| p.as_str().into()),
        needs: s.needs.into_iter().map(need_out).collect(),
    }
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct NearDoneFfi {
    pub messages: u32,
    pub conversations: u32,
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Once, at app start: the platform hooks, what this device can do, and where an incoming transfer is spooled (app-private
    /// storage; `None` = next to the media cache).
    pub fn near_configure(&self, platform: Arc<dyn NearPlatformFfi>, caps: NearCapsFfi, work_dir: Option<String>) {
        let c = nr::NearCaps {
            phone: caps.phone, os: cl_near_os(&caps.os), ble_adv: caps.ble_adv, ble_scan: caps.ble_scan, lan_listen: caps.lan_listen, lan_dial: caps.lan_dial, concurrent: caps.concurrent,
        };
        let mut cfg = nr::NearConfig::new(c);
        cfg.work_dir = work_dir.map(Into::into);
        // Server v14: configuring binds this session to the device (and re-binds it on `device_session_required`): needs the runtime.
        let _g = self.rt.enter();
        self.engine.near_configure(Arc::new(PlatformBridge(platform)), cfg);
    }

    /// TRANSFER ONLY (the local-network transfer between this account's own devices, contract section 7): like `near_configure`, but the core
    /// never calls `/devices/register` (no boot bind, no `device_session_required` rebind) and every sign-in start (`near_show_code`,
    /// `near_scan_invite`, `near_approve_scan`, `near_approve_typed`, `near_show_invite`) returns an error. `near_own_request`, the holder's
    /// sheet and every command work. Pass `ble_adv` / `ble_scan` false (nothing here uses Bluetooth).
    pub fn near_configure_transfer_only(&self, platform: Arc<dyn NearPlatformFfi>, caps: NearCapsFfi, work_dir: Option<String>) {
        let c = nr::NearCaps {
            phone: caps.phone, os: cl_near_os(&caps.os), ble_adv: caps.ble_adv, ble_scan: caps.ble_scan, lan_listen: caps.lan_listen, lan_dial: caps.lan_dial, concurrent: caps.concurrent,
        };
        let mut cfg = nr::NearConfig::transfer_only(c);
        cfg.work_dir = work_dir.map(Into::into);
        let _g = self.rt.enter();
        self.engine.near_configure(Arc::new(PlatformBridge(platform)), cfg);
    }

    /// Server v14: bind the current session to this device (`POST /devices/register`, idempotent). The core already does this at `near_configure`
    /// and whenever the server answers `device_session_required`; call it again after a sign-in or a token change if you want it explicit.
    /// `false` = nothing to bind (signed out / no device yet). Does nothing when `near_configure` was never called (flag off).
    pub async fn near_bind_session(&self) -> Result<bool, ClError> {
        let e = self.engine.clone();
        Ok(self.rt.spawn(async move { e.near_bind_session().await }).await.map_err(super::join)??)
    }

    /// Be told about every state change (called on a core thread; hop to the UI thread). Replaces a previous listener.
    pub fn near_set_listener(&self, listener: Arc<dyn NearListener>) {
        let mut rx = self.engine.near_subscribe();
        let e = self.engine.clone();
        self.rt.spawn(async move {
            let _keep = &e;
            listener.on_state(state_ffi(rx.borrow_and_update().clone()));
            while rx.changed().await.is_ok() { listener.on_state(state_ffi(rx.borrow_and_update().clone())); }
        });
    }

    /// Report this device's local-network access: `granted` | `denied` (refused, the app can ask again: Android 17+ `ACCESS_LOCAL_NETWORK` the first time) |
    /// `denied_permanently` (refused, only Settings can change it: iOS Local Network, always) | `firewall` (desktop hosts) | `unknown`. While the check needs
    /// the local network and it is `denied*`, the session WAITS (up to the permission grace, 20 s) showing `needs`; a later `granted` resumes it. When a local-network leg then fails, the refusal screens'
    /// `lan_cause` is `denied` / `firewall` instead of `not_found`. Call it whenever the platform learns something (permission result, an
    /// attributable bind / dial failure). Added in round 2.
    pub fn near_set_local_network(&self, state: String) { self.engine.near_set_local_network(nr::LocalNetwork::parse(&state)) }

    pub fn near_state(&self) -> NearStateFfi { state_ffi(self.engine.near_state()) }

    /// What is wrong with this device's radios and permissions RIGHT NOW (empty = nothing), read from `NearPlatformFfi.ble_adapter()` and the last
    /// `near_set_local_network`. Call it before starting a sign-in to show the explaining pop-up up front. Empty before `near_configure`.
    pub fn near_readiness(&self) -> Vec<NearNeedFfi> { self.engine.near_readiness().unwrap_or_default().into_iter().map(need_out).collect() }

    /// "Continue without Bluetooth" on the pop-up: stop waiting for the fix; the check falls through to the local network now.
    pub fn near_skip_bluetooth(&self) { self.engine.near_skip_bluetooth() }

    /// The person came back from the system permission dialog / Settings: re-read the permission state into `needs` now. (The core also polls
    /// `ble_adapter()` every 50 ms while it waits, so the check resumes without this call; it only makes the pop-up state update at once.)
    pub fn near_permissions_changed(&self) { self.engine.near_permissions_changed() }

    // ── starting a session (one of these per screen entry) ──
    /// New device: show a code. `typed`: also the `XXXX·XXXX` code for two computers with no camera.
    pub fn near_show_code(&self, typed: bool) -> Result<(), ClError> { let _g = self.rt.enter(); Ok(self.engine.near_show_code(typed)?) }
    /// New device: scan the code a signed-in device shows (`cipherline://near-invite/1?...`).
    pub fn near_scan_invite(&self, qr_text: String) -> Result<(), ClError> { let _g = self.rt.enter(); Ok(self.engine.near_scan_invite(&qr_text)?) }
    /// Approver: scan the code a new device shows (`cipherline://near/1?...`).
    pub fn near_approve_scan(&self, qr_text: String) -> Result<(), ClError> { let _g = self.rt.enter(); Ok(self.engine.near_approve_scan(&qr_text)?) }
    /// Approver: the typed code (any case, `-`, `·` or spaces, Crockford look-alikes).
    pub fn near_approve_typed(&self, text: String) -> Result<(), ClError> { let _g = self.rt.enter(); Ok(self.engine.near_approve_typed(&text)?) }
    /// Approver: show a code for a new device to scan.
    pub fn near_show_invite(&self) -> Result<(), ClError> { let _g = self.rt.enter(); Ok(self.engine.near_show_invite()?) }
    /// Settings: "Transfer from another device" — ask one of this account's other devices for its history.
    pub fn near_own_request(&self, target_device_id: String) -> Result<(), ClError> { let _g = self.rt.enter(); Ok(self.engine.near_own_request(&target_device_id)?) }

    // ── commands on the running session ──
    /// Approver / own sender: Approve (and transfer when `transfer`). Runs the biometric gate first, through the platform.
    pub fn near_approve(&self, transfer: bool, include_attachments: bool) -> bool {
        self.engine.near_command(nr::NearCommand::Approve { transfer, include_attachments })
    }
    pub fn near_deny(&self) -> bool { self.engine.near_command(nr::NearCommand::Deny) }
    /// New device: "Continue" on the account confirmation.
    pub fn near_confirm_identity(&self) -> bool { self.engine.near_command(nr::NearCommand::ConfirmIdentity) }
    /// New device: "This isn't my account".
    pub fn near_reject_identity(&self) -> bool { self.engine.near_command(nr::NearCommand::RejectIdentity) }
    /// Either side, while transferring: pause (contract 11.9). The other device is told with `abort { paused }` and waits.
    pub fn near_pause(&self) -> bool { self.engine.near_command(nr::NearCommand::Pause) }
    /// Resume a transfer this device paused (a new connection, the normal `want` path). The other device, if it paused, resumes by itself.
    pub fn near_resume(&self) -> bool { self.engine.near_command(nr::NearCommand::Resume) }
    /// Stop everything and return to idle (a running session becomes `cancelled`).
    pub fn near_cancel(&self) { let _g = self.rt.enter(); self.engine.near_cancel() }

    // ── platform feedback ──
    pub fn near_ble_seen(&self, uuid: String) { self.engine.near_ble_seen(&uuid) }
    pub fn near_biometric_result(&self, request_id: String, outcome: BioOutcomeFfi) {
        self.engine.near_biometric_result(&request_id, match outcome { BioOutcomeFfi::Passed => nr::BioOutcome::Passed, BioOutcomeFfi::Failed => nr::BioOutcome::Failed, BioOutcomeFfi::Cancelled => nr::BioOutcome::Cancelled })
    }

    // ── an interrupted incoming transfer ──
    pub fn near_incoming_progress(&self) -> Option<TransferProgressFfi> { self.engine.near_incoming_progress().map(prog) }
    pub fn near_incoming_discard(&self) { self.engine.near_incoming_discard() }
    /// "Keep what arrived": apply the verified records an interrupted or stopped transfer holds.
    pub async fn near_keep_partial(&self) -> Result<NearDoneFfi, ClError> {
        let e = self.engine.clone();
        let d = self.rt.spawn(async move { e.near_keep_partial().await }).await.map_err(super::join)??;
        Ok(NearDoneFfi { messages: d.messages, conversations: d.conversations })
    }
}

fn cl_near_os(s: &str) -> cl_sync::near::NearOs { cl_sync::near::NearOs::parse(s) }

#[cfg(test)]
mod tests {
    use super::*;

    /// F3: `history_allowed` crosses the FFI so the platform sheets can drop "Approve and transfer history" (and say "same network") after a
    /// local-network proof. The default is approve-only.
    #[test]
    fn history_allowed_crosses_the_ffi_and_defaults_to_approve_only() {
        let mut s = nr::NearState::default();
        s.offer = Some(nr::TransferOffer { history_allowed: true, available: true, ..Default::default() });
        let o = state_ffi(s.clone()).offer.unwrap();
        assert!(o.history_allowed && o.available);
        s.offer = Some(nr::TransferOffer { available: true, ..Default::default() });
        assert!(!state_ffi(s).offer.unwrap().history_allowed, "a local-network proof never offers the history");
        assert!(!TransferOfferFfi::default().history_allowed);
    }
}
