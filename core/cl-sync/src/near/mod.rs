//! Proximity sign-in and local-network history transfer: the phone-side orchestration on top of `cl-near`.
//!
//! Contract: `docs/plans/proximity-signin-protocol.md`; the pure protocol is `core/cl-near`; the server half is the
//! monorepo's `apps/api/src/link` (`LINK_NEAR_ENABLED`). This module owns, for ONE session at a time:
//!
//! * the four roles a phone can play (new device showing a code, new device scanning an invite, approver scanning a
//!   code, approver showing an invite) plus the typed-code variants (`sess`),
//! * the HTTP relay transport and the server calls (`http`),
//! * the Bluetooth-first / local-network-second proximity procedure (`prox`),
//! * the transfer adapters over the backup record plan (`xfer`),
//! * the own-device ("Transfer from another device", contract section 7) control-message transport (`own`).
//!
//! The UI renders from ONE observable [`NearState`] ([`Engine::near_subscribe`]) and drives the session with
//! [`NearCommand`]s. The platform supplies radios, interface prefixes and the biometric gate through [`NearPlatform`];
//! nothing here calls a platform API directly. There is no command that approves without a verified proof: the approval
//! signature is built from a `cl_near::proof::ProximityProof`, which only a verified Bluetooth exchange or an
//! authenticated on-link TLS connection can produce.
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_near::lan::{LanPolicy, LanTimeouts};
use tokio::sync::{mpsc, oneshot, watch};

use crate::engine::Engine;
use crate::link::ConfirmIdentity;
use crate::{Result, SyncError};

/// The operating system as the platform states it (re-exported so FFI and CLI need no direct cl-near dependency).
pub use cl_near::relay::Os as NearOs;

pub mod http;
pub mod own;
pub mod prox;
pub mod sess;
pub mod xfer;
#[cfg(any(test, feature = "near-loopback"))]
pub mod fake;
#[cfg(test)]
pub(crate) mod tests;

/// Developer tracing (`CL_NEAR_DEBUG=1`) prints relay messages and failures to stderr. L4: those messages carry the sealed channel's plaintext
/// (capabilities, addresses, identity keys), so the switch exists in DEBUG builds only: in a release build this is a constant `false` and the
/// environment variable is not even read.
#[inline]
pub(crate) fn debug_on() -> bool { cfg!(debug_assertions) && std::env::var_os("CL_NEAR_DEBUG").is_some() }

/// A debug trace line: stderr, and also appended to the file named by `CL_NEAR_DEBUG_FILE` (an XCUITest-launched simulator app has no console).
/// Callers check `debug_on()` first, so release builds never get here.
pub(crate) fn trace(line: &str) {
    eprintln!("{line}");
    if let Some(p) = std::env::var_os("CL_NEAR_DEBUG_FILE") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{} {line}", cl_net::api::now_ms()); }
    }
}

/// A spawned task that stops when its owner drops it. A bare `JoinHandle` detaches on drop, so a cancelled session (its task is aborted)
/// would leave its local-network listener and its receiver running, still writing into the spool.
pub(crate) struct Task<T>(tokio::task::JoinHandle<T>);

impl<T: Send + 'static> Task<T> {
    pub fn spawn<F: std::future::Future<Output = T> + Send + 'static>(f: F) -> Self { Self(tokio::spawn(f)) }
}

impl<T> Task<T> {
    pub fn abort(&self) { self.0.abort(); }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) { self.0.abort(); }
}

impl<T> std::future::Future for Task<T> {
    type Output = std::result::Result<T, tokio::task::JoinError>;
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> { std::pin::Pin::new(&mut self.0).poll(cx) }
}

// ── what the platform declares and provides ─────────────────────────────────────────────────

/// What this device can do. `phone` follows `cl-near`'s rule (a phone is a device that can advertise over Bluetooth).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NearCaps {
    /// A phone (declared explicitly as `kind` in `caps`; it decides who listens on the local network).
    pub phone: bool,
    /// Used for the desktop-to-desktop listener choice (contract 11.6).
    pub os: NearOs,
    pub ble_adv: bool,
    pub ble_scan: bool,
    pub lan_listen: bool,
    pub lan_dial: bool,
    /// Linux desktops run Bluetooth and local network together (contract 4.1); everyone else falls through.
    pub concurrent: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BleAdapter {
    /// The platform has not said yet (permission prompt open, radio powering up). Waits at most 3 s (contract 4.1).
    Unknown,
    Usable,
    /// Bluetooth is switched off.
    Off,
    /// The permission was refused, and the system will ask again if the app does (Android: `shouldShowRequestPermissionRationale`, or the first
    /// denial). The pop-up's action is "Allow".
    Denied,
    /// The permission was refused and the system will NOT ask again (iOS: `CBManager.authorization == .denied`, always; Android: denied twice or
    /// "don't ask again"; also a restricted device). The pop-up's action is "Open Settings".
    DeniedPermanently,
    /// No Bluetooth hardware, or the OS blocks advertising/scanning for this app.
    Unsupported,
}

/// What the platform knows about this device's access to the local network, reported through [`Engine::near_set_local_network`]. The core cannot
/// tell "denied" or "blocked by a firewall" from "nothing there" by itself (a refused permission and a silent network look the same on a socket), so
/// the refusal screen's `lan` cause is only `denied` / `firewall` when the platform said so (contract 11.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalNetwork {
    /// Not known (the default): a failed local-network leg is `not_found`.
    #[default]
    Unknown,
    Granted,
    /// The OS permission was refused and the app can still ask (Android 17+ `ACCESS_LOCAL_NETWORK` the first time).
    Denied,
    /// Refused and the system will not ask again: only Settings can change it (iOS Local Network: always).
    DeniedPermanently,
    /// A firewall blocks listening or dialing (desktop hosts; Windows Defender Firewall).
    Firewall,
}

impl LocalNetwork {
    pub fn parse(s: &str) -> Self {
        match s { "granted" => Self::Granted, "denied" => Self::Denied, "denied_permanently" => Self::DeniedPermanently, "firewall" => Self::Firewall, _ => Self::Unknown }
    }
    pub fn as_str(self) -> &'static str {
        match self { Self::Unknown => "unknown", Self::Granted => "granted", Self::Denied => "denied", Self::DeniedPermanently => "denied_permanently", Self::Firewall => "firewall" }
    }
}

/// One address of one network interface, as the platform reports it (Android `LinkProperties`, iOS `getifaddrs`,
/// desktop `if-addrs`). Leave out loopback, VPN/tunnel and cellular interfaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetIface {
    pub index: u32,
    pub name: String,
    pub addr: std::net::IpAddr,
    pub prefix_len: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BioOutcome {
    Passed,
    Failed,
    Cancelled,
}

/// Everything the core asks of the platform. All methods are quick and non-blocking; results come back through
/// [`Engine::near_ble_seen`] and [`Engine::near_biometric_result`].
pub trait NearPlatform: Send + Sync {
    fn ble_adapter(&self) -> BleAdapter;
    /// Advertise exactly this one 128-bit service UUID (`xxxxxxxx-xxxx-...`): not connectable, no local name, foreground only,
    /// until [`Self::ble_advertise_stop`] (the core stops it within 20 s).
    fn ble_advertise_start(&self, uuid: &str);
    fn ble_advertise_stop(&self);
    /// Scan for every 128-bit service UUID and feed each one seen to [`Engine::near_ble_seen`] (duplicates are fine).
    fn ble_scan_start(&self);
    fn ble_scan_stop(&self);
    fn interfaces(&self) -> Vec<NetIface>;
    /// Show the biometric (or device PIN / password) gate; answer with `near_biometric_result(request_id, ..)`.
    fn request_biometric(&self, request_id: &str, reason: &str);
}

/// Timings and sizes. Defaults are the contract's; tests shrink them.
#[derive(Clone, Copy, Debug)]
pub struct NearTuning {
    /// Minimum spacing of relay GETs and POSTs (server buckets: GET 100 per 10 s, POST 20 per 10 s per device). 400 ms while active, backing
    /// off to 1 s after 5 s without a message.
    pub relay_poll: Duration,
    /// Spacing of the new device's `GET /link/sessions/:id` (bucket 60 per 10 s, shared by everyone behind one address).
    pub session_poll: Duration,
    /// The shower's secret rotation.
    pub rotate_every: Duration,
    /// Re-open a not-yet-scanned session this long before the server says it ends (the session's own `ttl_s`; contract 11.7: it can
    /// grow to 5 minutes, so nothing here assumes 120 s).
    pub reopen_margin: Duration,
    /// The approval sheet (and the biometric on it) ends this long before the server's remaining `expires_in_s` runs out.
    pub expiry_margin: Duration,
    /// How long A waits for N's `hello_ack` after posting hello.
    pub hello_timeout: Duration,
    /// How long either side waits for the peer's `caps`.
    pub caps_timeout: Duration,
    /// A phone listener waits this long for the peer to connect; a dialer waits this long for the `lan_offer`.
    pub lan_wait: Duration,
    pub lan: LanTimeouts,
    /// The longest the approver may sit on the approval sheet. This is only an upper bound (default: the contract's 5 minute session
    /// maximum); the real limit follows the server's `expires_in_s`, which is authoritative (contract 11.7).
    pub approval_wait: Duration,
    /// Attachments are split into records of at most this many bytes (contract section 10: 16 MiB).
    pub part_bytes: u64,
    /// Frame wait inside a transfer.
    pub step_timeout: Duration,
    /// Reconnect attempts inside one transfer (listener port and certificate are kept, contract section 10).
    pub resume_attempts: u32,
    /// The approver's poll of its invites (bucket `linkClaim` 10 / 10 s, shared with scan / approve / grant; two live invites).
    pub invite_poll: Duration,
    /// Retired by the security round (F9): the local-network probe after a Bluetooth proof no longer blocks the approval sheet (it starts after the
    /// sheet is on screen and reports into it, see `TransferOffer::available`). Kept so existing configurations still build; nothing reads it.
    pub probe_wait: Duration,
    /// The longest a paused transfer is kept (the listener and `K_xfer` live that long) before it is given up as interrupted.
    pub pause_cap: Duration,
    /// How long an interrupted incoming transfer (its spool and `K_xfer`) is kept before it is wiped (contract 11.15).
    pub spool_ttl: Duration,
    /// How long the Bluetooth leg (and the local-network leg when it is the proof) WAITS for the person to fix a permission or switch Bluetooth on, while
    /// `NearState::needs` says what is wrong, before falling through (contract 4.1 falls through at once; this is the owner's "pop-up explaining it is
    /// needed"). `near_skip_bluetooth` ends the wait early; a grant ends it with Bluetooth working. 0 = fall through at once.
    pub permission_grace: Duration,
    /// Tests: run the rotation / Bluetooth clocks this many times faster (the contract's 30 s / 12 s / 20 s caps stay what they are).
    pub time_accel: u32,
    pub lan_policy: LanPolicy,
    /// Server v14: a scan that meets someone else's provisional pin (404 = another account's, 409 `link_already_scanning` = another device of this
    /// account) is retried once after this long (the server's pin lasts 10 s unless that device posts its first relay message).
    pub pin_retry: Duration,
}

impl Default for NearTuning {
    fn default() -> Self {
        Self {
            relay_poll: Duration::from_millis(400),
            session_poll: Duration::from_millis(1500),
            rotate_every: cl_near::code::ROTATE_EVERY,
            reopen_margin: Duration::from_secs(20),
            expiry_margin: Duration::from_secs(10),
            hello_timeout: Duration::from_secs(20),
            caps_timeout: Duration::from_secs(20),
            lan_wait: Duration::from_secs(20),
            lan: LanTimeouts::default(),
            approval_wait: Duration::from_secs(5 * 60),
            part_bytes: 16 * 1024 * 1024,
            step_timeout: Duration::from_secs(120),
            resume_attempts: 4,
            invite_poll: Duration::from_millis(2500),
            probe_wait: Duration::from_secs(9),
            pause_cap: Duration::from_secs(15 * 60),
            spool_ttl: Duration::from_secs(24 * 3600),
            permission_grace: Duration::from_secs(20),
            time_accel: 1,
            lan_policy: LanPolicy::default(),
            pin_retry: Duration::from_millis(10_500),
        }
    }
}

impl NearTuning {
    /// Tests and the cl-cli demo only: accept loopback on the LAN leg.
    #[cfg(any(test, feature = "near-loopback"))]
    pub fn allow_loopback(mut self) -> Self {
        self.lan_policy = LanPolicy::DangerousAllowLoopback;
        self
    }
}

#[derive(Clone)]
pub struct NearConfig {
    pub caps: NearCaps,
    pub tune: NearTuning,
    /// Run the existing `link_confirm` (persist the session, register the device) when the person confirms the account.
    /// Tests that start from an already-provisioned engine turn it off.
    pub finish_sign_in: bool,
    /// Where an incoming transfer is spooled (app-private storage). Default: next to the media cache.
    pub work_dir: Option<std::path::PathBuf>,
    /// `true` (default) = the full proximity sign-in build: bind the device session at boot and re-bind it on `403 device_session_required`
    /// (server v14). `false` = TRANSFER ONLY (contract section 7, own devices on the local network): nothing is sent to `/devices/register`, no
    /// rebind hook is installed, and every sign-in entry point (`near_show_code`, `near_scan_invite`, `near_approve_scan`, `near_approve_typed`,
    /// `near_show_invite`) refuses with a state error. Own-device request, the holder's sheet, approve / deny / pause / resume and keep-what-arrived work.
    pub bind_session: bool,
}

impl NearConfig {
    pub fn new(caps: NearCaps) -> Self { Self { caps, tune: NearTuning::default(), finish_sign_in: true, work_dir: None, bind_session: true } }
    /// The transfer-only configuration (see [`NearConfig::bind_session`]).
    pub fn transfer_only(caps: NearCaps) -> Self { Self { bind_session: false, ..Self::new(caps) } }
}

/// The contract's timers (rotation, Bluetooth caps) are read from this, so tests can run them faster than real time.
#[derive(Clone, Copy)]
pub(crate) struct Clock { start: std::time::Instant, accel: u32 }

impl Clock {
    pub fn new(accel: u32) -> Self { Self { start: std::time::Instant::now(), accel: accel.max(1) } }
    pub fn now(&self) -> std::time::Instant { self.start + self.start.elapsed() * self.accel }
}

// ── the observable state ────────────────────────────────────────────────────────────────────

/// The state names are shared with the Windows host (its `idle ... failed` list); differences are listed in the hand-off:
/// `scanning` (approver reading a code / looking up a typed one) is added, `proving_ble` / `proving_lan` carry what is being
/// tried now, `proof_verified` is "this side's proximity step is finished", and the reason for a `refused` is a field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    /// New device: opening a session with the server (or joining an invite). Approver showing a code: creating an invite.
    CreatingSession,
    /// New device / approver: the code (QR text and/or typed code) is on screen. `code`.
    ShowingCode,
    /// Approver: reading the scanned / typed code and asking the server about it.
    Scanning,
    /// The other device answered (scan or hello verified): the encrypted channel is up.
    PeerConnected,
    /// Capabilities are being exchanged and the plan (who advertises, who listens) is made.
    Negotiating,
    ProvingBle,
    ProvingLan,
    /// This side's proximity step finished (approver: a verified proof exists; new device: it did its part).
    ProofVerified,
    /// Approver: the sheet (device name, how proximity was proven, Approve and transfer / Approve only / Deny).
    /// New device: "Approve on your other device".
    AwaitingApproval,
    /// Approver: the person chose Approve: biometric, signature, approve, grant. New device: the approver is doing that.
    Approving,
    /// Approver: signed and granted. New device: name the account and wait for Continue (`identity`).
    Approved,
    Transferring,
    /// A connection dropped mid-transfer and is reconnecting (resumes at the first record the receiver lacks), OR the transfer was paused
    /// on purpose: `NearState::paused` tells which (`None` = dropped).
    TransferPaused,
    Done,
    /// `refusal` says why (no_proximity, denied, locked, not_my_account, biometric_failed).
    Refused,
    Expired,
    Cancelled,
    Failed,
}

impl Phase {
    /// The session is still running (not idle and not at an end screen).
    pub fn is_live(self) -> bool { !matches!(self, Phase::Idle | Phase::Done | Phase::Refused | Phase::Expired | Phase::Failed | Phase::Cancelled) }

    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Idle => "idle", Phase::CreatingSession => "creating_session", Phase::ShowingCode => "showing_code", Phase::Scanning => "scanning",
            Phase::PeerConnected => "peer_connected", Phase::Negotiating => "negotiating", Phase::ProvingBle => "proving_ble", Phase::ProvingLan => "proving_lan",
            Phase::ProofVerified => "proof_verified", Phase::AwaitingApproval => "awaiting_approval", Phase::Approving => "approving", Phase::Approved => "approved",
            Phase::Transferring => "transferring", Phase::TransferPaused => "transfer_paused", Phase::Done => "done", Phase::Refused => "refused",
            Phase::Expired => "expired", Phase::Cancelled => "cancelled", Phase::Failed => "failed",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    #[default]
    None,
    /// The signed-out device being signed in (shows a code or scans an invite).
    NewDevice,
    /// The signed-in device approving (scans a code, or shows an invite).
    Approver,
    /// Settings transfer between two signed-in devices: this device HOLDS the history and sends it.
    OwnSender,
    /// Settings transfer: this device asked for the history and receives it.
    OwnReceiver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prox { Bluetooth, LocalNetwork }

/// Who paused a transfer (contract 11.9). `phase == TransferPaused` with `paused == None` is an INTERRUPTED transfer that is reconnecting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paused {
    /// This device (the person tapped Pause). Waits for [`NearCommand::Resume`].
    Me,
    /// The other device paused; this one keeps trying to reconnect and carries on when the other resumes.
    Peer,
}

impl Paused {
    pub fn as_str(self) -> &'static str { match self { Paused::Me => "me", Paused::Peer => "peer" } }
}

impl Prox {
    pub fn as_str(self) -> &'static str { match self { Prox::Bluetooth => "bluetooth", Prox::LocalNetwork => "wifi" } }
}

/// Something the person has to fix for the proximity check to work, for the "this is needed for authentication" pop-up. Stable codes:
///
/// | `code` | `what` | `action` | pop-up |
/// |---|---|---|---|
/// | `bluetooth_denied` | `bluetooth` | `ask` | "Allow Bluetooth" -> request the permission again |
/// | `bluetooth_denied_permanently` | `bluetooth` | `open_settings` | "Open Settings" |
/// | `bluetooth_off` | `bluetooth` | `turn_on` | Android: system "turn on Bluetooth" request; iOS: Settings / Control Center |
/// | `bluetooth_unsupported` | `bluetooth` | `none` | informational (no Bluetooth LE hardware / blocked): the local network is used |
/// | `local_network_denied` | `local_network` | `ask` | "Allow local network" (Android 17+, first refusal) |
/// | `local_network_denied_permanently` | `local_network` | `open_settings` | "Open Settings" (iOS) |
/// | `local_network_firewall` | `local_network` | `none` | desktop firewall: informational |
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need { pub what: &'static str, pub code: &'static str, pub action: &'static str }

/// The needs implied by what the platform reports (pure; tested).
pub fn needs_of(ble: BleAdapter, lan: LocalNetwork) -> Vec<Need> {
    let mut v = vec![];
    match ble {
        BleAdapter::Denied => v.push(Need { what: "bluetooth", code: "bluetooth_denied", action: "ask" }),
        BleAdapter::DeniedPermanently => v.push(Need { what: "bluetooth", code: "bluetooth_denied_permanently", action: "open_settings" }),
        BleAdapter::Off => v.push(Need { what: "bluetooth", code: "bluetooth_off", action: "turn_on" }),
        BleAdapter::Unsupported => v.push(Need { what: "bluetooth", code: "bluetooth_unsupported", action: "none" }),
        BleAdapter::Usable | BleAdapter::Unknown => {}
    }
    match lan {
        LocalNetwork::Denied => v.push(Need { what: "local_network", code: "local_network_denied", action: "ask" }),
        LocalNetwork::DeniedPermanently => v.push(Need { what: "local_network", code: "local_network_denied_permanently", action: "open_settings" }),
        LocalNetwork::Firewall => v.push(Need { what: "local_network", code: "local_network_firewall", action: "none" }),
        LocalNetwork::Granted | LocalNetwork::Unknown => {}
    }
    v
}

/// `needs_of` for a given session role. The own-device transfer never uses Bluetooth (`ble_allowed: false`: the peer is found by the E2EE message and
/// the same-network proof is the LAN leg), so a refusal there must not ask for the Bluetooth permission: found live, the Android off-LAN refusal screen
/// put "Bluetooth is needed to sign in" over "isn't on the same Wi-Fi" (lan-transfer e2e round 2).
pub fn needs_for_role(role: Role, ble: BleAdapter, lan: LocalNetwork) -> Vec<Need> {
    let mut v = needs_of(ble, lan);
    if matches!(role, Role::OwnReceiver | Role::OwnSender) { v.retain(|n| n.what != "bluetooth"); }
    v
}

/// What the person can do when proximity is slow or failing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hint {
    BluetoothOff,
    BluetoothDenied,
    BluetoothUnavailable,
    /// "Put both devices on the same Wi-Fi."
    SameNetwork,
    MoveCloser,
}

impl Hint {
    pub fn as_str(self) -> &'static str {
        match self { Hint::BluetoothOff => "bluetooth_off", Hint::BluetoothDenied => "bluetooth_denied", Hint::BluetoothUnavailable => "bluetooth_unavailable", Hint::SameNetwork => "same_network", Hint::MoveCloser => "move_closer" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Neither Bluetooth nor the local network connected the two devices (contract 4.3): no sign-in.
    NoProximity,
    /// The approver (or this person) said no.
    Denied,
    /// Too many wrong attempts burned the session.
    Locked,
    Expired,
    /// The person chose "not my account".
    NotMyAccount,
    /// The approver's biometric failed or was cancelled.
    BiometricFailed,
    /// Own-device: the holder's ENGINE declined because it was in another session (answer revision 2, `busy: true`); its person was
    /// never asked.
    Busy,
    /// Own-device: a plain decline from an OLDER holder (no `rev`) while this device's earlier, unanswered request to it can still be on
    /// its screen. Such a holder answers every new request with "no" until that sheet is answered or times out (desktop 0.1.4-staging.281,
    /// "the PC said no", 2026-11-25), so it is not the person's "not now".
    EarlierRequest,
}

impl Refusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Refusal::NoProximity => "no_proximity", Refusal::Denied => "denied", Refusal::Locked => "locked", Refusal::Expired => "expired",
            Refusal::NotMyAccount => "not_my_account", Refusal::BiometricFailed => "biometric_failed",
            Refusal::Busy => "busy", Refusal::EarlierRequest => "earlier_request",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShownCode {
    /// Render LOCALLY as a QR (`cipherline://near/1?...` or `cipherline://near-invite/1?...`). Changes every 30 s.
    pub qr_text: Option<String>,
    /// `XXXX-XXXX` for the camera-less (desktop to desktop) pairing.
    pub typed_code: Option<String>,
    pub expires_in_s: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerInfo {
    pub label: String,
    pub platform: Option<String>,
}

/// What the approval sheet offers (contract 4.3, D6).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferOffer {
    /// F3 policy: the history may be offered AT APPROVAL TIME only when the proof was Bluetooth. A local-network proof means "a device that
    /// holds the code is on the same Wi-Fi", which is much weaker than "within radio range"; with that proof the approval is APPROVE ONLY and
    /// the history goes afterwards through the own-device transfer (Settings), whose peer is authenticated by its E2EE device identity.
    /// The sheet must drop "Approve and transfer history" when this is false, and say "same network" rather than "nearby". The core also
    /// refuses an `Approve { transfer: true }` while this is false.
    pub history_allowed: bool,
    /// A local-network path exists (and `history_allowed`), so "Approve and transfer history" can be offered.
    pub available: bool,
    /// The total is still being counted.
    pub estimating: bool,
    pub total_bytes: u64,
    /// Without attachments.
    pub text_bytes: u64,
    pub record_count: u32,
    /// History messages that would be sent, and the attachments (distinct files) with their bytes: the sheet shows
    /// "N messages, M attachments (X MB)". Filled when the sender has sized the transfer (`estimating` false).
    pub messages: u32,
    pub attachments: u32,
    pub attachment_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TransferProgress {
    pub sending: bool,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub records_done: u32,
    pub records_total: u32,
    /// A connection dropped; reconnecting.
    pub reconnecting: bool,
    /// Paused on purpose (by this person or by the other device), not dropped (contract 11.9).
    pub paused: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DoneSummary {
    pub messages: u32,
    pub conversations: u32,
    /// The person signed in without history (approve only, or the transfer did not run).
    pub no_history: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NearState {
    pub phase: Phase,
    pub role: Role,
    /// Bumps on every change, so a poller can tell.
    pub rev: u64,
    pub code: Option<ShownCode>,
    pub peer: Option<PeerInfo>,
    pub checking: Option<Prox>,
    pub hint: Option<Hint>,
    /// How proximity was proven (`bluetooth` for `ble`, `wifi` for `lan`), once known.
    pub proven: Option<Prox>,
    pub offer: Option<TransferOffer>,
    /// A biometric is being asked for.
    pub biometric_pending: bool,
    pub identity: Option<ConfirmIdentity>,
    pub transfer: Option<TransferProgress>,
    /// Set while `phase == TransferPaused` because someone paused on purpose; `None` there means the connection dropped (interrupted).
    pub paused: Option<Paused>,
    pub refusal: Option<Refusal>,
    /// What each proof said on a refusal / `no_proximity` abort (contract 11.3): `ble` is ok | off | denied | no_adapter | not_found | skipped, `lan` is ok | not_found | denied | firewall | skipped. Both sides show the same.
    pub ble_cause: Option<String>,
    pub lan_cause: Option<String>,
    /// A transfer stopped but verified records are held: "Keep what arrived" is possible (`near_keep_partial`).
    pub partial: Option<TransferProgress>,
    /// Machine reason on `failed` (`near_disabled`, `session_gone`, `network`, `timeout`, `protocol`, `storage`, `cancelled` ...).
    pub failure: Option<String>,
    pub message: Option<String>,
    pub done: Option<DoneSummary>,
    /// What the person has to fix (permissions, Bluetooth off, local network): drives the explaining pop-up. Set while the check is WAITING for a fix
    /// (`phase` `proving_ble` / `proving_lan`) and kept on the refusal screen. Empty when nothing is wrong. Cleared by itself once the platform
    /// reports the fix (`ble_adapter()` usable again / `near_set_local_network("granted")`).
    pub needs: Vec<Need>,
}

/// What the UI can ask of a running session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NearCommand {
    /// Approver: Approve (and transfer when `transfer`). Runs the biometric gate first.
    Approve { transfer: bool, include_attachments: bool },
    /// Approver: "Not me" / Deny.
    Deny,
    /// New device: "Continue" on the account confirmation.
    ConfirmIdentity,
    /// New device: "This isn't my account".
    RejectIdentity,
    /// Either side, while transferring: pause (contract 11.9). Sends `abort { reason: "paused" }`; the other side is told and waits.
    Pause,
    /// Either side, while paused by this device: resume (a new connection and the normal `want` path).
    Resume,
}

// ── the engine-side runtime ─────────────────────────────────────────────────────────────────

struct Active {
    gen: u64,
    /// Own-device holder: the device whose offer this session's sheet answers, while the person has not acted on it yet (cleared on
    /// Send / Not now). A new offer from that same device replaces such a sheet ("the PC said no" fix, 2026-11-25).
    sheet_from: Option<String>,
    /// Own-device holder: the device this session answers, for the whole session (unlike `sheet_from`). A new offer from it replaces the
    /// session in any state: its core runs one request at a time, so it abandoned this one (Cancel / Try again / app killed and restarted).
    holder_for: Option<String>,
    cmd: mpsc::UnboundedSender<NearCommand>,
    ble: mpsc::UnboundedSender<String>,
    task: Option<tokio::task::AbortHandle>,
    role: Role,
    platform: Arc<dyn NearPlatform>,
}

struct Inner {
    active: Option<Active>,
    bio: HashMap<String, oneshot::Sender<BioOutcome>>,
    /// An own-device offer that arrived while idle (settings transfer): waiting for the person.
    pending_own: Option<own::PendingOffer>,
    own: Option<own::OwnRoute>,
    /// L3: per-peer cooldown for unsolicited own-device offers.
    cooldown: own::OfferCooldown,
    /// The nonces of the last offers handed over: one sheet and one answer per offer, however often it is delivered.
    seen_offers: std::collections::VecDeque<[u8; 16]>,
    /// Own-device requester: when this device last sent an offer to each device that has not answered it (yet). An entry younger than
    /// [`own::HOLDER_SHEET_MS`] means that holder can still be showing it (see [`Refusal::EarlierRequest`]).
    unanswered: HashMap<String, i64>,
}

/// One per engine. At most one near session is active at a time; starting another cancels the first.
pub struct NearRt {
    inner: Mutex<Inner>,
    gen: AtomicU64,
    state: watch::Sender<NearState>,
    bio_seq: AtomicU64,
    pub(crate) configured: Mutex<Option<(Arc<dyn NearPlatform>, NearConfig)>>,
    /// Tests: replaces the own-device control-message transport.
    pub(crate) own_send: Mutex<Option<Arc<dyn own::OwnSend>>>,
    /// Tests: every state a session published, in order (a watch receiver can coalesce; this cannot).
    /// What the platform last said about local-network access (`near_set_local_network`).
    pub(crate) local_net: Mutex<LocalNetwork>,
    /// "Continue without Bluetooth" was chosen for the current session.
    pub(crate) skip_ble: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(crate) state_log: Mutex<Vec<NearState>>,
}

impl Default for NearRt {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner { active: None, bio: HashMap::new(), pending_own: None, own: None, cooldown: Default::default(), seen_offers: Default::default(), unanswered: HashMap::new() }),
            gen: AtomicU64::new(0),
            state: watch::channel(NearState::default()).0,
            bio_seq: AtomicU64::new(0),
            configured: Mutex::new(None),
            own_send: Mutex::new(None),
            local_net: Mutex::new(LocalNetwork::Unknown),
            skip_ble: std::sync::atomic::AtomicBool::new(false),
            #[cfg(test)]
            state_log: Mutex::new(vec![]),
        }
    }
}

/// What a session task holds: its generation (a stale task can never overwrite a newer session's state) and handles.
#[derive(Clone)]
pub(crate) struct Ctx {
    pub engine: Arc<Engine>,
    pub platform: Arc<dyn NearPlatform>,
    pub cfg: NearConfig,
    pub gen: u64,
    pub own_send: Option<Arc<dyn own::OwnSend>>,
}

impl Ctx {
    /// Publish a new state if this session is still the current one.
    pub(crate) fn publish(&self, f: impl FnOnce(&mut NearState)) {
        let rt = &self.engine.near;
        let g = rt.inner.lock().unwrap();
        if g.active.as_ref().map(|a| a.gen) != Some(self.gen) { return; }
        rt.state.send_modify(|s| { f(s); s.rev += 1; });
        #[cfg(test)]
        rt.state_log.lock().unwrap().push(rt.state.borrow().clone());
    }

    pub(crate) fn set(&self, s: NearState) {
        let rev_keep = self.engine.near.state.borrow().rev;
        self.publish(move |cur| { *cur = s; cur.rev = rev_keep; });
    }

    pub(crate) fn fail(&self, code: &str, message: &str) {
        if debug_on() { eprintln!("[near] fail {code}: {message}"); }
        let (code, message) = (code.to_owned(), message.to_owned());
        self.publish(move |s| { s.phase = Phase::Failed; s.failure = Some(code); s.message = Some(message); s.biometric_pending = false; s.checking = None; });
    }

    pub(crate) fn refuse(&self, why: Refusal) {
        // A refusal for lack of proximity keeps what the person can fix (Bluetooth off / denied, local network denied) for the refusal screen.
        let role = self.engine.near.state.borrow().role;
        let needs = if why == Refusal::NoProximity { needs_for_role(role, self.platform.ble_adapter(), *self.engine.near.local_net.lock().unwrap()) } else { vec![] };
        self.publish(move |s| { if !needs.is_empty() { s.needs = needs; } s.phase = if why == Refusal::Expired { Phase::Expired } else { Phase::Refused }; s.refusal = Some(why); s.biometric_pending = false; s.checking = None; });
    }

    /// Ask the platform for the biometric gate and wait for the answer.
    pub(crate) async fn biometric(&self, reason: &str) -> BioOutcome {
        let id = format!("bio-{}", self.engine.near.bio_seq.fetch_add(1, Ordering::Relaxed) + 1);
        let (tx, rx) = oneshot::channel();
        self.engine.near.inner.lock().unwrap().bio.insert(id.clone(), tx);
        self.publish(|s| s.biometric_pending = true);
        self.platform.request_biometric(&id, reason);
        let r = rx.await.unwrap_or(BioOutcome::Cancelled);
        self.engine.near.inner.lock().unwrap().bio.remove(&id);
        self.publish(|s| s.biometric_pending = false);
        r
    }
}

fn end_session_err(e: impl std::fmt::Display) -> SyncError { SyncError::State(e.to_string()) }

impl Engine {
    /// The current state (poll it) — or [`Engine::near_subscribe`] to be told.
    /// The platform reports its local-network access (call whenever it learns: a permission result, a failed bind or dial it can attribute).
    /// A failed local-network leg is then reported as `denied` / `firewall` instead of `not_found`.
    pub fn near_set_local_network(&self, state: LocalNetwork) { *self.near.local_net.lock().unwrap() = state; }

    /// The `lan` cause for a leg that did not connect.
    pub(crate) fn near_lan_cause(&self) -> &'static str {
        match *self.near.local_net.lock().unwrap() { LocalNetwork::Denied | LocalNetwork::DeniedPermanently => "denied", LocalNetwork::Firewall => "firewall", _ => "not_found" }
    }

    /// "Continue without Bluetooth" on the permission pop-up: stop waiting for the fix; the check falls through to the local network now.
    pub fn near_skip_bluetooth(&self) { self.near.skip_ble.store(true, Ordering::SeqCst); }

    /// What is wrong with this device's radios and permissions RIGHT NOW (empty = nothing), read from the platform. Call it BEFORE starting a sign-in
    /// (Bluetooth is declared and asked for only when the sign-in is on), to show the explaining pop-up up front. `None` until `near_configure`.
    pub fn near_readiness(&self) -> Option<Vec<Need>> {
        let (platform, _) = self.near.configured.lock().unwrap().clone()?;
        Some(needs_of(platform.ble_adapter(), *self.near.local_net.lock().unwrap()))
    }

    /// The platform's permission or radio state changed (the person came back from the system dialog or Settings): re-read it into the running
    /// session's `needs` now instead of at the next 50 ms tick. Harmless with no session.
    pub fn near_permissions_changed(&self) {
        let g = self.near.inner.lock().unwrap();
        let Some(a) = g.active.as_ref() else { return };
        let needs = needs_of(a.platform.ble_adapter(), *self.near.local_net.lock().unwrap());
        let gen = a.gen;
        drop(g);
        self.near_publish_needs(gen, needs);
    }

    pub(crate) fn near_publish_needs(&self, gen: u64, needs: Vec<Need>) {
        let g = self.near.inner.lock().unwrap();
        if g.active.as_ref().map(|a| a.gen) != Some(gen) || self.near.state.borrow().needs == needs { return; }
        self.near.state.send_modify(|s| { s.needs = needs; s.rev += 1; });
    }

    pub fn near_state(&self) -> NearState { self.near.state.borrow().clone() }

    pub fn near_subscribe(&self) -> watch::Receiver<NearState> { self.near.state.subscribe() }

    /// Cancel whatever is running and return to idle (also what "Cancel" / back does).
    pub fn near_cancel(&self) {
        let mut g = self.near.inner.lock().unwrap();
        let mut was_new_device = false;
        if let Some(a) = g.active.take() {
            was_new_device = a.role == Role::NewDevice;
            if let Some(t) = &a.task { t.abort(); }
            a.platform.ble_advertise_stop();
            a.platform.ble_scan_stop();
        }
        g.bio.clear();
        g.pending_own = None;
        g.own = None;
        drop(g);
        // a paused flag only means something while a transfer (or its spool) exists
        if self.near_spool().progress().is_none() { self.near_set_paused(false); }
        // Only a NEW device holds the sign-in slot (and its half-minted session); an approver's tokens must never be touched.
        let had_new = if was_new_device { self.link_minted_refresh() } else { None };
        if was_new_device { self.link_cancel(); }
        if let Some(r) = had_new {
            if let Ok(h) = tokio::runtime::Handle::try_current() { let e = self.arc(); h.spawn(async move { e.link_revoke(&r).await; }); }
        }
        self.near.state.send_modify(|s| { let rev = s.rev + 1; let was = s.phase != Phase::Idle && !matches!(s.phase, Phase::Done | Phase::Refused | Phase::Expired | Phase::Failed | Phase::Cancelled); *s = NearState::default(); if was { s.phase = Phase::Cancelled; } s.rev = rev; });
    }

    /// Is session `gen` still the active one? `false` once it was cancelled or replaced (see `prox::CancelNotice`).
    pub(crate) fn near_gen_active(&self, gen: u64) -> bool {
        self.near.inner.lock().unwrap().active.as_ref().is_some_and(|a| a.gen == gen)
    }

    /// Send a command to the running session. Returns false when there is none.
    pub fn near_command(&self, cmd: NearCommand) -> bool {
        self.near.inner.lock().unwrap().active.as_ref().is_some_and(|a| a.cmd.send(cmd).is_ok())
    }

    /// The platform saw a 128-bit service UUID while scanning (any UUID: the core filters).
    pub fn near_ble_seen(&self, uuid: &str) {
        if let Some(a) = self.near.inner.lock().unwrap().active.as_ref() { let _ = a.ble.send(uuid.to_owned()); }
    }

    /// The answer to [`NearPlatform::request_biometric`].
    pub fn near_biometric_result(&self, request_id: &str, outcome: BioOutcome) {
        if let Some(tx) = self.near.inner.lock().unwrap().bio.remove(request_id) { let _ = tx.send(outcome); }
    }

    /// Register a new session (cancelling the old one) and return its channels. The caller spawns the task and then calls
    /// [`Engine::near_attach`].
    pub(crate) fn near_begin(&self, platform: Arc<dyn NearPlatform>, role: Role) -> (u64, mpsc::UnboundedReceiver<NearCommand>, mpsc::UnboundedReceiver<String>) {
        self.near_cancel();
        self.near.skip_ble.store(false, Ordering::SeqCst);
        let gen = self.near.gen.fetch_add(1, Ordering::SeqCst) + 1;
        let (ctx_tx, ctx_rx) = mpsc::unbounded_channel();
        let (ble_tx, ble_rx) = mpsc::unbounded_channel();
        let mut g = self.near.inner.lock().unwrap();
        g.active = Some(Active { gen, sheet_from: None, holder_for: None, cmd: ctx_tx, ble: ble_tx, task: None, role, platform });
        drop(g);
        self.near.state.send_modify(|s| { let rev = s.rev + 1; *s = NearState { role, rev, ..Default::default() }; });
        (gen, ctx_rx, ble_rx)
    }

    pub(crate) fn near_attach(&self, gen: u64, task: tokio::task::AbortHandle) {
        let mut g = self.near.inner.lock().unwrap();
        if let Some(a) = g.active.as_mut().filter(|a| a.gen == gen) { a.task = Some(task); } else { task.abort(); }
    }

    pub(crate) fn near_is_idle(&self) -> bool { self.near.inner.lock().unwrap().active.is_none() }

    /// xfer-bg: an own-device session (asking for the history, or holding it) runs entirely over the E2EE message channel until the local
    /// network leg: `near_offer` -> `near_answer` -> `near_msg` (caps, lan_offer, proof) each ride a message, and the other device waits only
    /// 20 s for each step. A backgrounded phone whose socket was closed by the background grace (battery-3) only sees those messages when a
    /// push wakes it, by which time the desktop has given up. So the live socket is kept while such a session runs (bounded: the core ends an
    /// unanswered request after `approval_wait` + 10 s and a stalled proof after its step timeouts).
    #[cfg(test)]
    pub(crate) fn near_test_set_phase(&self, phase: Phase) { self.near.state.send_modify(|s| s.phase = phase); }

    pub(crate) fn near_wants_socket(&self) -> bool {
        let g = self.near.inner.lock().unwrap();
        own_session_wants_socket(g.active.as_ref().map(|a| a.role), self.near.state.borrow().phase)
    }

    /// The session task ended: drop the radio and the slot (state stays so the UI can show the end screen).
    /// The session task ended on its own. Returns true when it was still THE active session (not cancelled or replaced meanwhile).
    pub(crate) fn near_release(&self, gen: u64) -> bool {
        let mut g = self.near.inner.lock().unwrap();
        if g.active.as_ref().is_some_and(|a| a.gen == gen) {
            if let Some(a) = g.active.take() { a.platform.ble_advertise_stop(); a.platform.ble_scan_stop(); }
            return true;
        }
        false
    }
}

pub(crate) fn err_text(e: impl std::fmt::Display) -> SyncError { end_session_err(e) }

pub(crate) type NResult<T> = std::result::Result<T, cl_near::NearError>;

#[allow(dead_code)]
pub(crate) fn unused(_: Result<()>) {}

/// Pure rule behind [`Engine::near_wants_socket`]: a live own-device session (either side) needs the message channel.
pub(crate) fn own_session_wants_socket(active_role: Option<Role>, phase: Phase) -> bool {
    matches!(active_role, Some(Role::OwnReceiver | Role::OwnSender)) && phase.is_live()
}
