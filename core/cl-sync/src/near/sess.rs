//! The session tasks: one per role, all publishing the same observable [`NearState`].
//!
//! ```text
//! new device, shows a code      show_code ─ rotate 30 s / re-open before 120 s ─► hello ─► proximity ─► wait for approval ─► claim ─► confirm ─► apply
//! new device, scans an invite   scan_invite ─► join ─► hello (one secret) ───────► proximity ─► wait for approval ─► ...
//! approver, scans a code        approve_scan / approve_typed ─► scan ─► hello ─► proximity ─► sheet ─► biometric ─► approve v2 ─► grant ─► send
//! approver, shows an invite     show_invite ─ rotate: a NEW invite every 30 s ─► join seen ─► hello ─► ... (as above)
//! own devices (Settings)        own_request / offer ─► answer ─► proximity (local network only) ─► send / receive
//! ```
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_near::approval::{link_approve_message_v2, Proximity};
use cl_near::code::{self, NearPayload, ProximitySecret, SecretRotor, TypedCode};
use cl_near::keys;
use cl_near::relay::{Message, RelayPeer, Side};
use cl_near::transfer::CancelToken;
use cl_near::NearError;
use cl_net::api::now_ms;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::engine::{keys as k, Engine};
use crate::{Result, SyncError};

use super::http::{self, HttpRelay};
use super::own::{self, Answer, EngineOwnSend, OwnPeer, OwnRoute, PendingOffer};
use super::prox::{self, Env, LanLeg, LanReady, Peer, ProxOutcome};
use super::xfer::{self, Prepared, Spool};
use super::*;

fn st(m: impl Into<String>) -> SyncError { SyncError::State(m.into()) }

impl Engine {
    /// Give the engine the platform hooks and capabilities once (at app start). Every session and every own-device offer uses them.
    pub fn near_configure(&self, platform: Arc<dyn NearPlatform>, cfg: NearConfig) {
        let bind = cfg.bind_session;
        *self.near.configured.lock().unwrap() = Some((platform, cfg));
        self.near_expire_spool();
        self.near_note_interrupted_request();
        // Transfer-only (`bind_session == false`): the prod server has no device-session binding, so nothing below runs.
        if !bind {
            self.api.set_device_rebind(None);
            return;
        }
        // Server v14 (the near flag is on, or `near_configure` would not have been called): every device route needs a session bound to this device.
        // A `403 device_session_required` re-registers and retries once; and the session is bound once now, at every boot.
        let weak = Arc::downgrade(&self.arc());
        self.api.set_device_rebind(Some(Arc::new(move || {
            let weak = weak.clone();
            Box::pin(async move {
                let Some(e) = weak.upgrade() else { return false };
                e.near_bind_session().await.unwrap_or(false)
            })
        })));
        if let Ok(h) = tokio::runtime::Handle::try_current() {
            let e = self.arc();
            h.spawn(async move { let _ = e.near_bind_session().await; });
        }
    }

    /// Server v14: `POST /devices/register` with the current session binds the session to this device (it is idempotent for a known identity key and
    /// answers the same device id). Call at every boot; it is also what the `403 device_session_required` retry runs. `Ok(false)` = nothing to bind
    /// (signed out, or this install has no device yet: the sign-in registers it). Never sends anything when the near flag is off.
    pub async fn near_bind_session(&self) -> Result<bool> {
        if !self.near.configured.lock().unwrap().as_ref().is_some_and(|(_, c)| c.bind_session) { return Ok(false); }
        let (Some(user_id), Some(mine)) = (self.user_id(), self.device_id()) else { return Ok(false) };
        if self.api.tokens().is_none() || self.meta(k::IDENTITY_SEED)?.is_none() { return Ok(false); }
        let identity = self.identity()?;
        let proof = cl_crypto::identity::sign_register_proof(&identity, &user_id, now_ms());
        let resp = self.api.register_device(&cl_net::dto::RegisterDeviceRequest {
            device_name: self.cfg.device_name.clone(),
            platform: self.cfg.api.platform.clone(),
            identity_key_pub_b64: proof.identity_key_pub_b64,
            identity_proof_sig_b64: proof.proof_sig_b64,
            proof_ts: proof.proof_ts,
        }).await?;
        if resp.device_id != mine {
            // The server knows this identity key under another id (a re-issued row): follow it, so `x-device-id` matches the bound session.
            cl_store::repo::meta_set(self.store.lock().unwrap().conn(), k::DEVICE_ID, &resp.device_id)?;
            self.api.set_device_id(Some(resp.device_id));
        }
        Ok(true)
    }

    /// Transfer-only builds refuse every sign-in entry (new device or approver) before anything is sent.
    fn near_require_sign_in(&self) -> Result<()> {
        match self.near.configured.lock().unwrap().as_ref() {
            Some((_, c)) if !c.bind_session => Err(st("Proximity sign-in is not available in this build; only the transfer between your own devices is.")),
            _ => Ok(()),
        }
    }

    fn near_spawn<F, Fut>(&self, role: Role, f: F) -> Result<()>
    where
        F: FnOnce(Ctx, mpsc::UnboundedReceiver<NearCommand>, mpsc::UnboundedReceiver<String>) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (platform, cfg) = self.near.configured.lock().unwrap().clone().ok_or_else(|| st("Proximity sign-in is not set up on this device."))?;
        let (gen, cmd_rx, ble_rx) = self.near_begin(platform.clone(), role);
        let own_send = self.near.own_send.lock().unwrap().clone();
        let ctx = Ctx { engine: self.arc(), platform, cfg, gen, own_send };
        let fut = f(ctx.clone(), cmd_rx, ble_rx);
        let is_new = role == Role::NewDevice;
        let h = tokio::spawn(async move {
            fut.await;
            // L10: a new-device session that ended (any failure, abort or refusal) while its sign-in slot still holds a half-done session must
            // not leave the session the claim minted alive on the server. A confirmed sign-in cleared the slot already, so this never
            // touches a persisted account.
            if ctx.engine.near_release(ctx.gen) && is_new && ctx.engine.link_is_open() { ctx.engine.link_cancel(); }
        });
        self.near_attach(gen, h.abort_handle());
        Ok(())
    }

    // ── new device ────────────────────────────────────────────────────────────────────────

    /// New device: show a code. `typed` adds the `XXXX-XXXX` code for a computer pair with no camera.
    pub fn near_show_code(&self, typed: bool) -> Result<()> {
        self.near_require_sign_in()?;
        self.near_spawn(Role::NewDevice, |ctx, cmd, ble| async move { run_new(ctx, NewStart::Show { typed }, cmd, ble).await })
    }

    /// New device: scan the code a signed-in device is showing (`cipherline://near-invite/1?...`).
    pub fn near_scan_invite(&self, qr_text: &str) -> Result<()> {
        self.near_require_sign_in()?;
        let inv = match code::parse(qr_text.trim()) {
            Ok(NearPayload::Invite(i)) => i,
            Ok(NearPayload::Near(_)) => return Err(st("That code is for signing a computer in from a phone that is already signed in. Scan it from the signed-in device instead.")),
            Err(_) => return Err(st("That isn't a Cipherline sign-in code.")),
        };
        self.near_spawn(Role::NewDevice, |ctx, cmd, ble| async move { run_new(ctx, NewStart::Invite(inv), cmd, ble).await })
    }

    // ── approver ──────────────────────────────────────────────────────────────────────────

    /// Approver: scan the code a new device is showing.
    pub fn near_approve_scan(&self, qr_text: &str) -> Result<()> {
        self.near_require_sign_in()?;
        let c = match code::parse(qr_text.trim()) {
            Ok(NearPayload::Near(c)) => c,
            Ok(NearPayload::Invite(_)) => return Err(st("That code is shown by a signed-in device for a device that is signed out, and this device is already signed in. On the device you want to sign in, scan it there.")),
            Err(_) => return Err(st("That isn't a Cipherline sign-in code.")),
        };
        self.near_spawn(Role::Approver, |ctx, cmd, ble| async move { run_approver(ctx, AStart::Scanned(c), cmd, ble).await })
    }

    /// Approver: the typed `XXXX-XXXX` the other computer shows.
    pub fn near_approve_typed(&self, text: &str) -> Result<()> {
        self.near_require_sign_in()?;
        let t = TypedCode::parse(text).map_err(|_| st("That isn't a valid code. It looks like XXXX-XXXX."))?;
        self.near_spawn(Role::Approver, |ctx, cmd, ble| async move { run_approver(ctx, AStart::Typed(t), cmd, ble).await })
    }

    /// Approver: show a code for a new device to scan (a fresh one every 30 s).
    pub fn near_show_invite(&self) -> Result<()> {
        self.near_require_sign_in()?;
        self.near_spawn(Role::Approver, |ctx, cmd, ble| async move { run_approver(ctx, AStart::ShowInvite, cmd, ble).await })
    }

    // ── own devices ───────────────────────────────────────────────────────────────────────

    /// Settings → "Transfer from another device": ask `target_device_id` (one of this account's other devices) for its history.
    pub fn near_own_request(&self, target_device_id: &str) -> Result<()> {
        let target = target_device_id.to_owned();
        self.near_spawn(Role::OwnReceiver, |ctx, cmd, ble| async move { run_own_receiver(ctx, target, cmd, ble).await })?;
        // xfer-bg: the answer and the proof ride the socket; keep it (or bring it back) even if the person leaves the app now.
        self.bg_socket_for_near();
        Ok(())
    }

    /// An `near_offer` from one of this account's other devices arrived (verified by the pipeline). Surfaces the approval sheet.
    pub(crate) fn near_own_offer_arrived(&self, offer: PendingOffer) {
        // B4 (found live, lan-transfer e2e round 2): an offer used to be dropped silently whenever ANY session was active, and a phone that
        // had tapped Transfer is "active" for up to five minutes while it waits for the other device's answer - so nothing it was asked
        // meanwhile (by the desktop, by cl-cli) ever showed the holder sheet. A request this device made that has not been answered yet
        // gives way to the request it just received (near_begin cancels it). Anything further along (a transfer, a sign-in, a sheet that is
        // already up) is not interrupted: the asking device is told "not now" so it does not wait for an answer that will never come.
        // a device whose offers keep being declined is ignored for a while: no sheet, no answer (L3)
        if self.near.inner.lock().unwrap().cooldown.muted(&offer.from_device, cl_net::api::now_ms()) { if debug_on() { super::trace("[near] offer dropped: cooldown"); } return; }
        // "The PC said no" (2026-11-25): a holder sheet the person has not acted on yet that the SAME device asked for is abandoned the moment
        // that device asks again (its core runs one request at a time and has moved on to the new nonce), so the new offer replaces it
        // instead of being told "no" for the rest of the sheet's five minutes.
        let (waiting_ask, same_sheet) = {
            let g = self.near.inner.lock().unwrap();
            let st = self.near.state.borrow();
            let a = g.active.as_ref();
            (
                a.is_some_and(|a| a.role == Role::OwnReceiver) && st.phase == Phase::AwaitingApproval,
                // the SAME device's earlier holder session, in any phase (sheet, proof, waiting, mid-transfer): it asked again, so it
                // abandoned that one and can never finish it. Only a person's live biometric prompt is left alone (it times out itself).
                a.is_some_and(|a| a.role == Role::OwnSender && (a.holder_for.as_deref() == Some(offer.from_device.as_str()) || a.sheet_from.as_deref() == Some(offer.from_device.as_str()))) && !st.biometric_pending && !matches!(st.phase, Phase::Done | Phase::Refused | Phase::Expired | Phase::Failed | Phase::Cancelled | Phase::Idle),
            )
        };
        if !self.near_is_idle() && !waiting_ask && !same_sheet {
            if debug_on() { super::trace("[near] offer declined: another session is active (busy)"); }
            let (to, nonce) = (offer.from_device.clone(), offer.nonce);
            if let Some(out) = self.near.own_send.lock().unwrap().clone() { out.send(&to, own::answer_busy(&nonce)); return; }
            let e = self.arc();
            tokio::spawn(async move {
                if let Ok(conv) = self_conversation(&e).await { own::OwnSend::send(&EngineOwnSend { engine: e.clone(), conversation_id: conv }, &to, own::answer_busy(&nonce)); }
            });
            return;
        }
        if waiting_ask && debug_on() { super::trace("[near] offer replaces this device's own unanswered request"); }
        if same_sheet && debug_on() { super::trace("[near] offer replaces the undecided sheet of the same device's earlier request"); }
        let from = offer.from_device.clone();
        match self.near_spawn(Role::OwnSender, |ctx, cmd, ble| async move { run_own_sender(ctx, offer, cmd, ble).await }) {
            Ok(()) => {
                {
                    let mut g = self.near.inner.lock().unwrap();
                    if let Some(a) = g.active.as_mut().filter(|a| a.role == Role::OwnSender) { a.holder_for = Some(from.clone()); a.sheet_from = Some(from); }
                }
                self.bg_socket_for_near();
            }
            Err(e) => { if debug_on() { super::trace(&format!("[near] offer dropped: {e}")); } }
        }
    }

    /// The holder sheet of session `gen` is (`Some(device)`) or is no longer (`None`) waiting for its person.
    fn near_set_sheet_from(&self, gen: u64, from: Option<String>) {
        let mut g = self.near.inner.lock().unwrap();
        if let Some(a) = g.active.as_mut().filter(|a| a.gen == gen) { a.sheet_from = from; }
    }

    /// What an interrupted incoming transfer already holds, for a "Paused — resume" row.
    pub fn near_incoming_progress(&self) -> Option<TransferProgress> {
        self.near_expire_spool();
        self.near_spool().progress()
    }

    /// "Keep what arrived" (contract 11.10): apply the verified records an interrupted or stopped transfer holds, in one account-bound
    /// import, then drop the spool. Attachments with missing parts are left out (they are optional records).
    pub async fn near_keep_partial(&self) -> Result<DoneSummary> {
        let spool = self.near_spool();
        let sum = xfer::apply(&self.arc(), &spool, true).await?;
        self.near.state.send_modify(|s| { s.rev += 1; s.phase = Phase::Done; s.done = Some(sum.clone()); s.partial = None; s.failure = None; });
        Ok(sum)
    }

    pub fn near_incoming_discard(&self) {
        self.near_spool().clear();
    }
}

/// The new device's view of A's informational `status` messages (contract 11.17): progress and which proof succeeded. Display only.
fn status_fn(ctx: &Ctx) -> prox::StatusFn {
    let ctx = ctx.clone();
    Arc::new(move |stage: String, proximity: Option<String>| {
        ctx.publish(move |s| {
            if s.role != Role::NewDevice { return; }
            match stage.as_str() {
                "checking_ble" => { s.checking = Some(Prox::Bluetooth); }
                "checking_lan" => { s.checking = Some(Prox::LocalNetwork); }
                "proof_ok" => { s.proven = Some(if proximity.as_deref() == Some("lan") { Prox::LocalNetwork } else { Prox::Bluetooth }); }
                "awaiting_user" => { if matches!(s.phase, Phase::Negotiating | Phase::ProvingBle | Phase::ProvingLan | Phase::ProofVerified) { s.phase = Phase::AwaitingApproval; } }
                _ => {}
            }
        });
    })
}

fn failure_of(e: &NearError) -> (&'static str, &'static str) {
    if super::debug_on() { eprintln!("[near] failure_of {e:?}"); }
    match e {
        NearError::Timeout(_) => ("timeout", "The other device did not answer in time. Try again."),
        // F4: the server named a different identity key for the new device than the device itself says it holds.
        NearError::IdentityMismatch => ("identity_mismatch", "This sign-in does not match the device that is showing it. Do not approve it. Show a new code and try again."),
        NearError::Auth(_) => ("bad_code", "That code didn't match. Show a new code on the new device and try again."),
        NearError::RelayLimit(_) => ("session_gone", "This sign-in ran out of time. Show a new code."),
        NearError::Transport(m) if m.contains("gone") => ("session_gone", "This sign-in ended. Show a new code."),
        // Server v14: after our scan went through, another of the person's devices took the pin over ("not yours" on the relay).
        NearError::Transport(m) if m == "link_wrong_account" || m == "link_already_scanning" => ("taken_over", "Another of your devices took over this sign-in. Scan the code again, or finish on the other device."),
        NearError::Transport(m) if m == "link_not_scanned" => ("not_scanned", "Scan the code on the new device first."),
        NearError::Transport(_) | NearError::Io(_) => ("network", "The connection was lost. Check your network and try again."),
        NearError::Cancelled => ("cancelled", "Cancelled."),
        NearError::Storage(_) => ("storage", "This device could not store the history. Free up some space and try again."),
        NearError::PeerAbort(_) => ("peer_aborted", "The other device stopped."),
        NearError::NoProof(_) => ("no_proof", "Nearness was not confirmed."),
        _ => ("protocol", "Something went wrong. Try again."),
    }
}

/// The approver's failure before the proximity result: a relay that says "not yours" / "gone" after our scan went through is another of the person's
/// devices taking the pin over (server v14), not a dead session.
fn approver_failure(took_over: &std::sync::atomic::AtomicBool, e: &NearError) -> (&'static str, &'static str) {
    if took_over.load(std::sync::atomic::Ordering::Relaxed) && matches!(e, NearError::Transport(_)) {
        return failure_of(&NearError::Transport("link_wrong_account".into()));
    }
    failure_of(e)
}

// ═══════════════════════════ new device ═══════════════════════════

enum NewStart {
    Show { typed: bool },
    Invite(code::InviteCode),
}

type Secrets = Arc<Mutex<Vec<ProximitySecret>>>;

/// What screens draw: the compact `CLN1:` form (contract 11.14), QR error-correction level Q.
fn render_qr(link_id: &str, en_pub: &[u8; 32], s: &ProximitySecret) -> String { code::build_near_compact(link_id, en_pub, s).unwrap_or_else(|_| code::build_near(link_id, en_pub, s)) }

async fn run_new(ctx: Ctx, start: NewStart, mut cmd: mpsc::UnboundedReceiver<NearCommand>, mut ble_rx: mpsc::UnboundedReceiver<String>) {
    let engine = ctx.engine.clone();
    let tune = ctx.cfg.tune;
    let clock = Clock::new(tune.time_accel);
    let (peer, link_id, en_priv, en_pub) = match &start {
        NewStart::Show { typed } => match show_and_wait_for_hello(&ctx, *typed, clock).await {
            Some(r) => r,
            None => return,
        },
        NewStart::Invite(inv) => {
            ctx.publish(|s| { s.phase = Phase::CreatingSession; });
            let nn = match engine.link_join_near_invite(&inv.invite_id).await {
                Ok(n) => n,
                Err(e) => return fail_with(&ctx, e),
            };
            let secret = ProximitySecret::from_bytes(*inv.secret.as_bytes());
            let relay = HttpRelay::new(engine.api.clone(), &nn.link_id, false, tune.relay_poll).with_token(nn.relay_token.clone());
            let pr = RelayPeer::new_device_accept(relay, &nn.link_id, &nn.ek_priv, &nn.identity_pub, move || vec![ProximitySecret::from_bytes(*secret.as_bytes())], Duration::from_secs(u64::from(nn.ttl_s.max(30)))).await;
            match pr {
                Ok(p) => (p, nn.link_id.clone(), nn.ek_priv.clone(), nn.en_pub),
                Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); }
            }
        }
    };
    let _ = (&en_priv, &en_pub);
    ctx.publish(|s| { s.phase = Phase::PeerConnected; s.code = None; });
    let keys = peer.session().keys().clone();
    let (pump, mut inbox) = prox::spawn_pump(Peer::Http(peer), Some(status_fn(&ctx)));
    let mut env = Env { ctx: &ctx, side: Side::N, link_id: link_id.clone(), keys, ble_allowed: true, clock, ble_rx: &mut ble_rx };
    let out = match prox::run(&mut env, &pump, &mut inbox).await {
        Ok(o) => o,
        Err(NearError::PeerAbort(r)) => return abort_outcome(&ctx, &r),
        Err(e) => {
            // The relay disappears when the approver denies (or the session ends) while this side is still proving: ask the session
            // what happened before calling it a failure.
            if matches!(&e, NearError::Transport(m) if m.contains("gone") || m == "closed") {
                if let Ok(p) = engine.link_poll().await {
                    match p.phase.as_str() {
                        "denied" => return ctx.refuse(if p.locked { Refusal::Locked } else { Refusal::Denied }),
                        "expired" => return ctx.refuse(Refusal::Expired),
                        _ => {}
                    }
                }
            }
            let (c, m) = failure_of(&e); return ctx.fail(c, m);
        }
    };
    let mut hint = out.hint;
    let mut lan = out.lan;
    if out.method.is_none() {
        // A decides. Give it a moment to say so; then show the same refusal either way.
        let theirs = tokio::select! {
            r = inbox.abort.recv() => r,
            _ = tokio::time::sleep(Duration::from_secs(8)) => None,
        };
        // Both screens say the same (contract 11.3): the verifier's causes win over this side's own view of the same failure.
        let (bc, lc) = (out.ble_cause, out.lan_cause);
        ctx.publish(move |s| {
            s.hint = hint;
            s.ble_cause = Some(theirs.as_ref().and_then(|t| t.ble.clone()).unwrap_or_else(|| bc.to_owned()));
            s.lan_cause = Some(theirs.as_ref().and_then(|t| t.lan.clone()).unwrap_or_else(|| lc.to_owned()));
        });
        return ctx.refuse(Refusal::NoProximity);
    }
    let proven = out.method.map(|m| if m == Proximity::Ble { Prox::Bluetooth } else { Prox::LocalNetwork });
    ctx.publish(move |s| { s.phase = Phase::ProofVerified; s.proven = proven; s.checking = None; s.hint = None; });
    ctx.publish(|s| { s.phase = Phase::AwaitingApproval; });
    hint = None;
    let _ = hint;

    // The receiver starts as soon as a connection exists; its progress rides along on whatever screen is up.
    let spool = match Spool::open(&engine, engine.near_spool_dir(&ctx.cfg.work_dir)) { Ok(s) => Arc::new(s), Err(e) => return ctx.fail("storage", &e.to_string()) };
    let pause = xfer::PauseCtl::default();
    let cancel = CancelToken::new();
    let mut recv_task: Option<Task<NResult<cl_near::transfer::RecvSummary>>> = None;
    let mut recv_done: Option<bool> = None; // Some(true) complete, Some(false) failed / none
    let mut pending_lan: Option<Task<NResult<LanReady>>> = None;
    // F3 policy: only a Bluetooth proof can be followed by a history transfer at approval time. After a local-network proof the connection was the
    // proof and nothing more: it is dropped here (the approver drops its end and sends no history; the own-device transfer is the way to move it later).
    match std::mem::replace(&mut lan, LanLeg::None) {
        LanLeg::Ready(r) if out.method == Some(Proximity::Ble) => recv_task = Some(spawn_recv(&ctx, &spool, &cancel, &pause, *r)),
        LanLeg::Pending(h) if out.method == Some(Proximity::Ble) => pending_lan = Some(h),
        _ => {}
    }

    let mut poll = tokio::time::interval(tune.session_poll);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut dead = pump.dead.clone();
    let mut confirmed = false;
    loop {
        tokio::select! {
            _ = poll.tick(), if !confirmed => {
                match engine.link_poll().await {
                    Ok(p) => match p.phase.as_str() {
                        "approving" => ctx.publish(|s| { if s.phase == Phase::AwaitingApproval { s.phase = Phase::Approving; } }),
                        "confirm" => {
                            let ident = p.identity.clone();
                            ctx.publish(move |s| { s.phase = Phase::Approved; s.identity = ident; });
                        }
                        "denied" => return ctx.refuse(if p.locked { Refusal::Locked } else { Refusal::Denied }),
                        "expired" => return ctx.refuse(Refusal::Expired),
                        "error" => return ctx.fail("sign_in", &p.message.unwrap_or_else(|| "Sign-in failed. Try again.".into())),
                        _ => {}
                    },
                    Err(e) => return fail_with(&ctx, e),
                }
            }
            c = cmd.recv() => match c {
                Some(NearCommand::ConfirmIdentity) if !confirmed => {
                    confirmed = true;
                    if ctx.cfg.finish_sign_in {
                        if let Err(e) = engine.link_confirm().await { return fail_with(&ctx, e); }
                    } else { engine.link_cancel(); }
                    break;
                }
                Some(NearCommand::RejectIdentity) => {
                    cancel.cancel();
                    let minted = engine.link_minted_refresh();
                    engine.link_cancel();
                    if let Some(r) = minted { engine.link_revoke(&r).await; }
                    let _ = pump.tx.send(Message::abort("denied"));
                    return ctx.refuse(Refusal::NotMyAccount);
                }
                Some(NearCommand::Pause) => pause.pause(),
                Some(NearCommand::Resume) => pause.resume(),
                Some(_) => {}
                None => return,
            },
            joined = async { pending_lan.as_mut().unwrap().await }, if pending_lan.is_some() => {
                pending_lan = None;
                if let Ok(Ok(r)) = joined { recv_task = Some(spawn_recv(&ctx, &spool, &cancel, &pause, r)); }
            }
            res = async { recv_task.as_mut().unwrap().await }, if recv_task.is_some() => {
                recv_task = None;
                if super::debug_on() { eprintln!("[sess] receive ended before confirm: {:?}", res.as_ref().map(|r| r.as_ref().map(|s| s.complete))); }
                recv_done = Some(matches!(res, Ok(Ok(ref s)) if s.complete));
            }
            Some(r) = inbox.abort.recv() => {
                let r = prox::abort_text(Some(r));
                // After the grant the approver leaves; "no transfer" (a closed connection) is not a failure of the sign-in.
                // Contract 11.16: an abort is honoured in every state, including while waiting for the approval.
                cancel.cancel();
                return abort_outcome(&ctx, &r);
            }
            _ = dead.changed() => {
                // The relay ended: normal once the claim deleted it. The poll above decides success; keep going without it.
                if !confirmed { tokio::time::sleep(Duration::from_millis(50)).await; }
            }
        }
        if confirmed { break; }
    }

    // Signed in. Wait for / apply the history if one is coming.
    if recv_task.is_some() || pending_lan.is_some() {
        ctx.publish(|s| { s.phase = Phase::Transferring; });
        if let Some(h) = pending_lan.take() { if let Ok(Ok(r)) = h.await { recv_task = Some(spawn_recv(&ctx, &spool, &cancel, &pause, r)); } }
        if let Some(t) = recv_task.take() {
            tokio::pin!(t);
            loop {
                tokio::select! {
                    res = &mut t => { if super::debug_on() { eprintln!("[sess] receive ended after confirm: {:?}", res.as_ref().map(|r| r.as_ref().map(|s| s.complete))); } recv_done = Some(matches!(res, Ok(Ok(ref s)) if s.complete)); break; }
                    _ = cancel.cancelled() => break,
                    c = cmd.recv() => match c {
                        Some(NearCommand::Pause) => pause.pause(),
                        Some(NearCommand::Resume) => pause.resume(),
                        Some(_) => {}
                        None => { cancel.cancel(); }
                    },
                }
            }
        }
    }
    finish_receive(&ctx, &engine, &spool, recv_done).await;
}

fn spawn_recv(ctx: &Ctx, spool: &Arc<Spool>, cancel: &CancelToken, pause: &xfer::PauseCtl, ready: LanReady) -> Task<NResult<cl_near::transfer::RecvSummary>> {
    let (c2, s2, cn, p2) = (ctx.clone(), spool.clone(), cancel.clone(), pause.clone());
    Task::spawn(async move { xfer::receive_with_resume(&c2, ready, &s2, &cn, &p2).await })
}

async fn finish_receive(ctx: &Ctx, engine: &Arc<Engine>, spool: &Spool, recv_done: Option<bool>) {
    match recv_done {
        Some(true) => match xfer::apply(engine, spool, false).await {
            Ok(sum) => ctx.publish(move |s| { s.phase = Phase::Done; s.done = Some(sum); s.transfer = None; }),
            Err(e) => ctx.fail("apply", &e.to_string()),
        },
        _ => {
            let held = spool.progress().is_some_and(|p| p.records_done > 0);
            let msg = held.then(|| "transfer_interrupted".to_owned());
            let keep = spool.keepable();
            ctx.publish(move |s| { s.phase = Phase::Done; s.done = Some(DoneSummary { no_history: true, ..Default::default() }); s.message = msg; s.transfer = None; s.partial = keep; });
        }
    }
}

/// `text` is `reason[:ble:lan]` (see `prox::abort_text`); reasons are the contract's closed set.
fn abort_outcome(ctx: &Ctx, text: &str) {
    let mut it = text.split(':');
    let reason = it.next().unwrap_or("");
    let (ble, lan) = (it.next().map(str::to_owned), it.next().map(str::to_owned));
    match reason {
        "no_proximity" => { ctx.publish(move |s| { s.ble_cause = ble; s.lan_cause = lan; }); ctx.refuse(Refusal::NoProximity) }
        "denied" => ctx.refuse(Refusal::Denied),
        "expired" => ctx.refuse(Refusal::Expired),
        "burned" => ctx.refuse(Refusal::Locked),
        "cancelled" => ctx.fail("peer_aborted", "The other device cancelled."),
        _ => ctx.fail("peer_aborted", "The other device stopped."),
    }
}

/// `(failure code, plain sentence)` for an engine error. `account_switch_required` is its own code: the UI offers the account switch
/// (`confirm_account_switch` / `cancel_account_switch`) instead of string-matching a sentence.
pub(crate) fn failure_code(e: &SyncError) -> (String, String) {
    match e {
        SyncError::Net(ne) => {
            let (c, m) = http::explain(ne);
            (if c.is_empty() { "network".to_owned() } else { c.trim_start_matches("link_").to_owned() }, m)
        }
        SyncError::AccountSwitchRequired => ("account_switch_required".to_owned(), "This phone holds another account. Choose whether to replace it.".to_owned()),
        other => ("error".to_owned(), other.to_string()),
    }
}

fn fail_with(ctx: &Ctx, e: SyncError) {
    let (code, msg) = failure_code(&e);
    ctx.fail(&code, &msg);
}

/// One session this device has open while it shows a code: its relay is being read for a hello, and the server keeps it until `ttl`.
/// Dropping it stops reading it.
struct OpenSession {
    serial: u64,
    nn: crate::link::NearNew,
    stash: Option<crate::link::StashedNew>,
    accept: tokio::task::AbortHandle,
    opened: tokio::time::Instant,
    ttl: Duration,
}

impl OpenSession {
    fn expired(&self) -> bool { self.opened.elapsed() >= self.ttl }
}

impl Drop for OpenSession {
    fn drop(&mut self) { self.accept.abort(); }
}

type NewConn = (RelayPeer<HttpRelay>, String, zeroize::Zeroizing<[u8; 32]>, [u8; 32]);

/// Open session(s), show the rotating code, and wait for a hello that verifies. A session nobody scanned is replaced by a new one
/// shortly before the server ends it (`ttl_s` is the server's, never assumed); the PREVIOUS session stays open, and keeps being read,
/// until it expires, so a typed code read a moment before the re-open still resolves (contract 11.1).
async fn show_and_wait_for_hello(ctx: &Ctx, typed: bool, clock: Clock) -> Option<NewConn> {
    let engine = &ctx.engine;
    let tune = ctx.cfg.tune;
    let mut previous: Vec<OpenSession> = vec![];
    let (done_tx, mut done_rx) = mpsc::unbounded_channel::<(u64, NResult<RelayPeer<HttpRelay>>)>();
    let mut serial = 0u64;
    loop {
        ctx.publish(|s| { if s.phase == Phase::Idle { s.phase = Phase::CreatingSession; } });
        let typed_code = typed.then(TypedCode::generate);
        let hash = match &typed_code {
            Some(t) => {
                let t2 = t.clone();
                match tokio::task::spawn_blocking(move || t2.lookup_hash_hex()).await { Ok(h) => Some(h), Err(_) => { ctx.fail("error", "Could not prepare the code."); return None; } }
            }
            None => None,
        };
        let nn = match engine.link_begin_near(hash).await {
            Ok(n) => n,
            Err(e) => { fail_with(ctx, e); return None; }
        };
        serial += 1;
        let ttl = Duration::from_secs(u64::from(nn.ttl_s.max(1)));
        let opened = tokio::time::Instant::now();
        let mut rotor = SecretRotor::new(clock.now());
        // F8: the typed secret is argon2id-stretched (64 MiB, ~0.25 s): off the async threads.
        let typed_secret = match &typed_code {
            Some(t) => {
                let (t2, l2) = (t.clone(), nn.link_id.clone());
                match tokio::task::spawn_blocking(move || t2.derive_secret(&l2)).await { Ok(s) => Some(s), Err(_) => { ctx.fail("error", "Could not prepare the code."); return None; } }
            }
            None => None,
        };
        let secrets: Secrets = Arc::new(Mutex::new(vec![ProximitySecret::from_bytes(*typed_secret.as_ref().unwrap_or(rotor.current()).as_bytes())]));
        let relay = HttpRelay::new(engine.api.clone(), &nn.link_id, false, tune.relay_poll).with_token(nn.relay_token.clone());
        let sec2 = secrets.clone();
        let (link_id, en_priv, tx, me, ik) = (nn.link_id.clone(), nn.ek_priv.clone(), done_tx.clone(), serial, nn.identity_pub);
        let accept = tokio::spawn(async move {
            let r = RelayPeer::new_device_accept(relay, &link_id, &en_priv, &ik, move || sec2.lock().unwrap().iter().map(|s| ProximitySecret::from_bytes(*s.as_bytes())).collect(), ttl + Duration::from_secs(30)).await;
            let _ = tx.send((me, r));
        });
        let (shown_id, shown_pub) = (nn.link_id.clone(), nn.en_pub);
        let show = |rotor: &SecretRotor, left: u32| {
            let s = typed_secret.as_ref().unwrap_or(rotor.current());
            let qr = render_qr(&shown_id, &shown_pub, s);
            let td = typed_code.as_ref().map(|t| t.display());
            ctx.publish(move |st| { st.phase = Phase::ShowingCode; st.code = Some(ShownCode { qr_text: Some(qr), typed_code: td, expires_in_s: left }); });
        };
        show(&rotor, nn.ttl_s);
        let mut cur = OpenSession { serial, nn, stash: None, accept: accept.abort_handle(), opened, ttl };
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let mut poll = tokio::time::interval(tune.session_poll);
        poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut scanned = false;
        loop {
            tokio::select! {
                Some((who, res)) = done_rx.recv() => {
                    if who == cur.serial {
                        match res {
                            Ok(peer) => return Some((peer, cur.nn.link_id.clone(), cur.nn.ek_priv.clone(), cur.nn.en_pub)),
                            Err(NearError::Timeout(_)) => { cur.stash = engine.link_take_new(); break; }
                            Err(e) => { let (c, m) = failure_of(&e); ctx.fail(c, m); return None; }
                        }
                    } else if let Some(i) = previous.iter().position(|p| p.serial == who) {
                        // A code from before the last re-open was used: that session becomes THE session (its candidate, keys and relay).
                        let mut p = previous.remove(i);
                        if let Ok(peer) = res {
                            if let Some(st) = p.stash.take() { engine.link_restore_new(st); }
                            return Some((peer, p.nn.link_id.clone(), p.nn.ek_priv.clone(), p.nn.en_pub));
                        }
                        // otherwise that older session ended on its own: forgotten
                    }
                }
                _ = tick.tick() => {
                    if typed_secret.is_none() && rotor.tick(clock.now()) {
                        let mut g = secrets.lock().unwrap();
                        g.clear();
                        g.extend(rotor.candidates().into_iter().map(|s| ProximitySecret::from_bytes(*s.as_bytes())));
                        drop(g);
                        show(&rotor, cur.ttl.saturating_sub(cur.opened.elapsed()).as_secs() as u32);
                    }
                    previous.retain(|p| !p.expired());
                    // re-open `reopen_margin` before the server ends the session, but never sooner than halfway (a short ttl must not thrash)
                    if !scanned && cur.opened.elapsed() >= cur.ttl.saturating_sub(tune.reopen_margin).max(cur.ttl / 2) { cur.stash = engine.link_take_new(); break; }
                }
                _ = poll.tick() => {
                    // Someone scanned (the session turned `scanned`) or it ended; the hello itself arrives through the relay.
                    if let Ok(p) = engine.link_poll().await {
                        match p.phase.as_str() {
                            "scanned" | "approving" | "confirm" => { scanned = true; }
                            "denied" => { ctx.refuse(if p.locked { Refusal::Locked } else { Refusal::Denied }); return None; }
                            _ => {}
                        }
                    }
                }
            }
        }
        // Nobody answered: a new session (new id, new key, new typed code) replaces this one on screen. This one is kept, still being
        // read, until the server ends it.
        previous.push(cur);
        while previous.len() > 2 { previous.remove(0); }
        ctx.publish(|s| { s.phase = Phase::CreatingSession; });
    }
}

// ═══════════════════════════ approver ═══════════════════════════

enum AStart {
    Scanned(code::NearCode),
    Typed(TypedCode),
    ShowInvite,
}

/// What an approver learned about the device it is about to approve.
struct Target {
    link_id: String,
    en_pub: [u8; 32],
    secret: ProximitySecret,
    new_key_b64: String,
    label: String,
    platform: Option<String>,
    /// The server's remaining session time when the approver joined (0 = not told).
    expires_in_s: u32,
}

fn decode_pub(b64: &str) -> Option<[u8; 32]> { <[u8; 32]>::try_from(cl_crypto::encoding::from_b64_node(b64).as_slice()).ok() }

async fn run_approver(ctx: Ctx, start: AStart, mut cmd: mpsc::UnboundedReceiver<NearCommand>, mut ble_rx: mpsc::UnboundedReceiver<String>) {
    let engine = ctx.engine.clone();
    let tune = ctx.cfg.tune;
    let clock = Clock::new(tune.time_accel);
    let api = engine.api.clone();
    let target = match start {
        AStart::Scanned(c) => {
            ctx.publish(|s| { s.phase = Phase::Scanning; });
            match scan(&ctx, &c.link_id, c.en_pub, c.secret).await { Some(t) => t, None => return }
        }
        AStart::Typed(t) => {
            ctx.publish(|s| { s.phase = Phase::Scanning; });
            let t2 = t.clone();
            let Ok(hash) = tokio::task::spawn_blocking(move || t2.lookup_hash_hex()).await else { return ctx.fail("error", "Could not read the code.") };
            let (link_id, ek) = match http::lookup(&api, &hash).await {
                Ok(r) => r,
                Err(e) => { let (c, m) = http::explain(&e); return ctx.fail(c.trim_start_matches("link_"), &m); }
            };
            let Some(en_pub) = decode_pub(&ek) else { return ctx.fail("protocol", "The server's answer was not understood.") };
            // F8: argon2id-stretched typed secret, off the async threads.
            let (t3, l3) = (t.clone(), link_id.clone());
            let Ok(secret) = tokio::task::spawn_blocking(move || t3.derive_secret(&l3)).await else { return ctx.fail("error", "Could not read the code.") };
            match scan(&ctx, &link_id, en_pub, secret).await { Some(t) => t, None => return }
        }
        AStart::ShowInvite => match show_invites(&ctx, clock).await { Some(t) => t, None => return },
    };
    // The server-relayed label (`target.label`) is deliberately NOT shown: the sealed caps carry the name (contract 11.2).
    let _ = (&target.label, &target.platform);
    ctx.publish(move |s| { s.phase = Phase::PeerConnected; s.code = None; });
    // The size of what could be sent is counted while the proximity exchange runs.
    let part = tune.part_bytes;
    let e2 = engine.clone();
    let mut prepared: Option<JoinHandle<Result<Prepared>>> = Some(tokio::task::spawn_blocking(move || e2.near_prepare(part)));
    let mut prepared_ready: Option<Prepared> = None;

    let relay = HttpRelay::new(api.clone(), &target.link_id, true, tune.relay_poll);
    let expiry = relay.expiry();
    let took_over = relay.took_over_flag();
    // Server v14: the first relay post (A's hello, inside `approver_connect`) COMMITS the scan's pin; nothing slow sits between the scan and it.
    expiry.seed(u64::from(target.expires_in_s));
    // F4: the key the server announced for the new device at scan. N seals ITS OWN identity key into the hello_ack; a mismatch ends the handshake
    // (`identity_mismatch`) before anything is shown, let alone signed.
    let Some(expected_ik) = decode_pub(&target.new_key_b64) else { return ctx.fail("protocol", "The other device did not identify itself.") };
    let peer = match RelayPeer::approver_connect(relay, &target.link_id, &target.en_pub, &target.secret, &expected_ik, tune.hello_timeout).await {
        Ok(p) => p,
        Err(NearError::Timeout(_)) => return ctx.fail("no_answer", "The other device did not answer. Make sure it is showing a fresh code."),
        Err(e) => { let (c, m) = approver_failure(&took_over, &e); return ctx.fail(c, m); }
    };
    let keys = peer.session().keys().clone();
    let (pump, mut inbox) = prox::spawn_pump(Peer::Http(peer), Some(status_fn(&ctx)));
    let mut env = Env { ctx: &ctx, side: Side::A, link_id: target.link_id.clone(), keys, ble_allowed: true, clock, ble_rx: &mut ble_rx };
    let out = match prox::run(&mut env, &pump, &mut inbox).await {
        Ok(o) => o,
        Err(NearError::PeerAbort(r)) => return abort_outcome(&ctx, &r),
        Err(e) => { let (c, m) = approver_failure(&took_over, &e); return ctx.fail(c, m); }
    };
    let abort_msg = prox::no_proximity_abort(&out);
    let ProxOutcome { method, proof, hint, lan, lan_deferred, peer, ble_cause, lan_cause, .. } = out;
    let Some(method) = method else {
        // Contract 4.3: neither worked. No sign-in, no weaker fallback. Both screens say the same thing (11.3).
        let _ = pump.tx.send(abort_msg);
        pump.flush().await; // let the pump post it
        ctx.publish(move |s| { s.hint = hint; s.ble_cause = Some(ble_cause.into()); s.lan_cause = Some(lan_cause.into()); });
        return ctx.refuse(Refusal::NoProximity);
    };
    // Contract 11.2: the sheet names the device by the label from the SEALED caps, never the server-relayed one.
    let peer_info = PeerInfo { label: if peer.label.is_empty() { "Unknown device".into() } else { peer.label.clone() }, platform: if peer.platform.is_empty() { None } else { Some(peer.platform.clone()) } };
    let proof = proof;
    let proven = if method == Proximity::Ble { Prox::Bluetooth } else { Prox::LocalNetwork };
    let mut lan = lan;
    // F3 policy: the history is offered at approval time only when the proof was Bluetooth. With a local-network proof the approval is APPROVE ONLY
    // (history afterwards through the own-device transfer, whose peer is authenticated by its E2EE device identity), and the sheet says so.
    let history_allowed = method == Proximity::Ble;
    // Contract 11.5, changed (F9): the local-network probe that decides whether "Approve and transfer history" can be offered starts only AFTER the
    // sheet is on screen (below), and never at all for a local-network proof. Failure is not a refusal.
    let mut offer = TransferOffer { history_allowed, available: false, estimating: true, ..Default::default() };
    let publish_sheet = |ctx: &Ctx, offer: &TransferOffer| {
        let (o, p) = (offer.clone(), peer_info.clone());
        ctx.publish(move |s| { s.phase = Phase::AwaitingApproval; s.proven = Some(proven); s.checking = None; s.hint = None; s.peer = Some(p); s.offer = Some(o); });
    };
    ctx.publish(move |s| { s.phase = Phase::ProofVerified; s.proven = Some(proven); });
    publish_sheet(&ctx, &offer);
    let _ = pump.tx.send(Message::status("awaiting_user", None));
    // F9: now the person can see who is asking: only now does this side dial (or open its listener) for the transfer probe.
    if let (true, Some(l)) = (history_allowed, lan_deferred) { lan = prox::spawn_lan(&mut env, &pump, &mut inbox, l); }
    pump.flush().await; // the Bluetooth result and the status messages must be on the relay before this side can finish

    // Contract 11.7: the sheet lasts as long as the SERVER says the session does (it extends it on activity, 120 s at a time, to 5 min),
    // minus a margin; `approval_wait` is only an upper bound. Nothing here assumes 120 s.
    let sheet_since = tokio::time::Instant::now();
    let mut expiry_tick = tokio::time::interval(Duration::from_millis(250));
    expiry_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut dead = pump.dead.clone();
    let mut lan_pending = match std::mem::replace(&mut lan, LanLeg::None) { LanLeg::Pending(h) => Some(h), other => { lan = other; None } };
    let decision = loop {
        tokio::select! {
            joined = async { lan_pending.as_mut().unwrap().await }, if lan_pending.is_some() => {
                lan_pending = None;
                match joined {
                    Ok(Ok(r)) => { lan = LanLeg::Ready(Box::new(r)); offer.available = true; let _ = pump.tx.send(Message::lan_probe_result(true, None)); }
                    // F9: one reason toward the peer, whatever failed
                    _ => { lan = LanLeg::Failed; offer.available = false; let _ = pump.tx.send(Message::lan_probe_result(false, Some(prox::LAN_FAILURE_TO_PEER))); }
                }
                publish_sheet(&ctx, &offer);
            }
            p = async { prepared.as_mut().unwrap().await }, if prepared.is_some() => {
                prepared = None;
                if let Ok(Ok(pr)) = p {
                    offer.estimating = false; offer.total_bytes = pr.total_bytes; offer.text_bytes = pr.text_bytes; offer.record_count = pr.record_count; offer.messages = pr.messages; offer.attachments = pr.attachments; offer.attachment_bytes = pr.attachment_bytes;
                    prepared_ready = Some(pr);
                } else { offer.estimating = false; }
                publish_sheet(&ctx, &offer);
            }
            c = cmd.recv() => match c {
                Some(NearCommand::Approve { transfer, include_attachments }) => {
                    ctx.publish(|s| { s.phase = Phase::Approving; s.message = None; });
                    // L2: the prompt names the device by the label from the SEALED caps (the one the sheet shows), never the server-relayed one.
                    // F3: `transfer` is honoured only when the proof allows history; otherwise this is an approve-only approval.
                    match ctx.biometric(&format!("Approve signing in {}", peer_info.label)).await {
                        BioOutcome::Passed => break Some((transfer && history_allowed, include_attachments)),
                        _ => {
                            ctx.publish(|s| { s.phase = Phase::AwaitingApproval; s.message = Some("biometric_failed".into()); });
                        }
                    }
                }
                Some(NearCommand::Deny) => break None,
                Some(_) => {}
                None => return,
            },
            Some(r) = inbox.abort.recv() => { return abort_outcome(&ctx, &prox::abort_text(Some(r))); }
            _ = dead.changed() => { return ctx.fail("network", "The connection to the other device was lost."); }
            _ = expiry_tick.tick() => {
                if sheet_since.elapsed() >= tune.approval_wait || expiry.left() <= tune.expiry_margin {
                    let _ = pump.tx.send(Message::abort("expired"));
                    pump.flush().await;
                    return ctx.refuse(Refusal::Expired);
                }
            }
        }
    };
    let Some((want_transfer, include_att)) = decision else {
        let _ = http::deny(&api, &target.link_id).await;
        let _ = pump.tx.send(Message::abort("denied"));
        pump.flush().await;
        return ctx.refuse(Refusal::Denied);
    };

    // ── sign and grant: only possible from here, because `proof` exists only after A verified one ──
    let (Some(user_id), Some(device_id)) = (engine.user_id(), engine.device_id()) else { return ctx.fail("not_signed_in", "Sign in first.") };
    let Some(proof) = proof.or_else(|| match &lan { LanLeg::Ready(r) => Some(r.conn.proof()), _ => None }) else { return ctx.fail("no_proof", "Nearness was not confirmed.") };
    let ts = now_ms().div_euclid(1000);
    let msg = match link_approve_message_v2(&user_id, &device_id, &target.link_id, &target.new_key_b64, &proof, ts) {
        Ok(m) => m,
        Err(_) => return ctx.fail("protocol", "This sign-in could not be approved."),
    };
    let identity = match engine.identity() { Ok(i) => i, Err(e) => return fail_with(&ctx, e) };
    let sig = cl_crypto::encoding::b64(&cl_crypto::keys::sign(&identity, msg.as_bytes()));
    pump.flush().await;
    let approved = match http::approve_v2(&api, &target.link_id, proof.method().as_str(), &sig, ts).await {
        Ok(a) => a,
        Err(e) => { let (c, m) = http::explain(&e); return ctx.fail(c.trim_start_matches("link_"), &m); }
    };
    let ek_b64 = cl_crypto::encoding::b64(&target.en_pub);
    let issued = crate::link::iso_now();
    let envelope = match cl_crypto::link::seal_link_grant_v2(&target.link_id, &approved.user_id, &approved.claim_secret, &approved.approved_by_device_id, &approved.approved_by_device_name, &issued, &ek_b64) {
        Ok(e) => e,
        Err(e) => return ctx.fail("crypto", &e.to_string()),
    };
    if let Err(e) = http::grant(&api, &target.link_id, &envelope).await { let (c, m) = http::explain(&e); return ctx.fail(c.trim_start_matches("link_"), &m); }
    ctx.publish(|s| { s.phase = Phase::Approved; });

    // ── optionally the history, over the local network ──
    if want_transfer {
        if let Some(h) = lan_pending.take() { lan = match h.await { Ok(Ok(r)) => LanLeg::Ready(Box::new(r)), _ => LanLeg::Failed }; }
        if prepared_ready.is_none() { if let Some(h) = prepared.take() { prepared_ready = h.await.ok().and_then(|r| r.ok()); } }
        if let (LanLeg::Ready(ready), Some(pr)) = (std::mem::replace(&mut lan, LanLeg::None), prepared_ready.as_ref()) {
            // Sealing the history under K_xfer (contract 11.15) reads every attachment once: say "transferring" while it runs.
            ctx.publish(|s| { s.phase = Phase::Transferring; s.transfer = Some(TransferProgress { sending: true, ..Default::default() }); });
            let mut source = match pr.source(include_att, ready.endpoint.xfer_key(), tune.part_bytes).await { Ok(s) => s, Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); } };
            let cancel = CancelToken::new();
            let pause = xfer::PauseCtl::default();
            let res = {
                let c2 = ctx.clone();
                let send = xfer::send_with_resume(&c2, *ready, &mut source, &cancel, &pause);
                tokio::pin!(send);
                loop {
                    tokio::select! {
                        r = &mut send => break r,
                        c = cmd.recv() => match c {
                            Some(NearCommand::Pause) => pause.pause(),
                            Some(NearCommand::Resume) => pause.resume(),
                            Some(_) => {}
                            None => { cancel.cancel(); }
                        }
                    }
                }
            };
            match res {
                Ok(_) => ctx.publish(|s| { s.phase = Phase::Done; s.done = Some(DoneSummary::default()); }),
                Err(e) => { let (c, m) = failure_of(&e); ctx.fail(c, m) }
            }
            return;
        }
        ctx.publish(|s| { s.message = Some("transfer_unavailable".into()); });
    }
    drop(lan);
    ctx.publish(|s| { s.phase = Phase::Done; s.done = Some(DoneSummary { no_history: true, ..Default::default() }); });
}

async fn scan(ctx: &Ctx, link_id: &str, en_pub: [u8; 32], secret: ProximitySecret) -> Option<Target> {
    // Server v14: the first scanner holds a provisional pin for 10 s (committed by its first relay post). Someone else's pin answers 404 (another
    // account) or 409 `link_already_scanning` (another device of this account); either may be gone 10 s later, so retry ONCE after `pin_retry`.
    let mut retried = false;
    loop {
        match http::scan(&ctx.engine.api, link_id).await {
            Ok(info) => {
                if !info.near { ctx.fail("protocol", "That device is not signing in this way. Update Cipherline on it."); return None; }
                let Some(key) = info.identity_key_pub_b64 else { ctx.fail("protocol", "The other device did not identify itself."); return None };
                if retried { ctx.publish(|s| { if s.message.as_deref() == Some("scan_retry") { s.message = None; } }); }
                return Some(Target { link_id: link_id.to_owned(), en_pub, secret, new_key_b64: key, label: info.device_label, platform: info.platform, expires_in_s: info.expires_in_s });
            }
            Err(e) if !retried && (e.status() == Some(404) || http::api_code(&e) == Some("link_already_scanning")) => {
                retried = true;
                ctx.publish(|s| { s.message = Some("scan_retry".into()); });
                tokio::time::sleep(ctx.cfg.tune.pin_retry).await;
            }
            Err(e) => { let (c, m) = http::explain(&e); ctx.fail(c.trim_start_matches("link_"), &m); return None; }
        }
    }
}

/// Show invites for a new device to scan. Rotation: a NEW invite (id and secret) every 30 s; the previous one stays live for one
/// more period. (One invite id has one hello slot, so a single invite cannot be tried against two secrets.)
async fn show_invites(ctx: &Ctx, clock: Clock) -> Option<Target> {
    let tune = ctx.cfg.tune;
    let api = ctx.engine.api.clone();
    struct Inv { id: String, secret: ProximitySecret, made: tokio::time::Instant, ttl: Duration }
    let mut live: Vec<Inv> = vec![];
    let mut tick = tokio::time::interval(Duration::from_millis(100));
    let mut poll = tokio::time::interval(tune.invite_poll);
    poll.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut rotor = SecretRotor::new(clock.now());
    let mut need_new = true;
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if rotor.tick(clock.now()) { need_new = true; }
                if need_new {
                    need_new = false;
                    match http::invite_create(&api).await {
                        Ok((id, ttl)) => {
                            let secret = ProximitySecret::generate();
                            let qr = code::build_invite_compact(&id, &secret).unwrap_or_else(|_| code::build_invite(&id, &secret));
                            live.push(Inv { id, secret, made: tokio::time::Instant::now(), ttl: Duration::from_secs(u64::from(ttl.max(2))) });
                            ctx.publish(move |s| { s.phase = Phase::ShowingCode; s.code = Some(ShownCode { qr_text: Some(qr), typed_code: None, expires_in_s: ttl }); });
                        }
                        Err(e) => { let (c, m) = http::explain(&e); ctx.fail(c.trim_start_matches("link_"), &m); return None; }
                    }
                    while live.len() > 2 { live.remove(0); }
                }
            }
            _ = poll.tick() => {
                let mut i = 0;
                while i < live.len() {
                    match http::invite_poll(&api, &live[i].id).await {
                        Ok(v) if v.state == "joined" || v.state == "approving" => {
                            let (Some(ek), Some(key)) = (v.ek_pub_b64.as_deref().and_then(decode_pub), v.identity_key_pub_b64.clone()) else { i += 1; continue };
                            if !v.near { ctx.fail("protocol", "That device is not signing in this way. Update Cipherline on it."); return None; }
                            let inv = live.remove(i);
                            return Some(Target { link_id: inv.id, en_pub: ek, secret: inv.secret, new_key_b64: key, label: v.device_label.unwrap_or_else(|| "Unknown device".into()), platform: v.platform, expires_in_s: 0 });
                        }
                        Ok(v) if v.state == "denied" => { ctx.refuse(if v.locked { Refusal::Locked } else { Refusal::Denied }); return None; }
                        Ok(v) if v.state == "expired" || v.state == "claimed" => { live.remove(i); }
                        Ok(_) => i += 1,
                        Err(e) if e.status() == Some(404) => { live.remove(i); }
                        Err(e) if e.is_transient() => i += 1,
                        Err(e) => { let (c, m) = http::explain(&e); ctx.fail(c.trim_start_matches("link_"), &m); return None; }
                    }
                }
                if live.is_empty() { need_new = true; }
                let now = tokio::time::Instant::now();
                live.retain(|i| now.duration_since(i.made) + Duration::from_secs(1) < i.ttl);
            }
        }
    }
}

// ═══════════════════════════ own devices ═══════════════════════════

async fn self_conversation(engine: &Arc<Engine>) -> Result<String> {
    if let Ok(Some(c)) = engine.meta("near_self_conv") { return Ok(c); }
    let me = engine.user_id().ok_or_else(|| st("not signed in"))?;
    let c = engine.open_dm(&me).await?;
    let _ = engine.with_store(|s| cl_store::repo::meta_set(s.conn(), "near_self_conv", &c));
    Ok(c)
}

/// xfer-bg: a request for the history that this process was still running when it died (Android closed the app in the background, the
/// person swiped it away, iOS reclaimed it). The core keeps no key or session across a restart (`K_xfer` and the ephemeral keys are per
/// session and only ever in memory), so it cannot be picked up again; but the person must not come back to a silent app. Only the other
/// device's id and the time are kept (no key material, no history), in the account's encrypted store, and only while the request runs.
pub(crate) const OWN_PENDING_KEY: &str = "near_own_pending";
/// An interrupted request older than this is not reported any more (the person has long moved on).
pub(crate) const OWN_PENDING_REPORT_MS: i64 = 30 * 60 * 1000;

/// Clears [`OWN_PENDING_KEY`] when the receiver task ends in any way (return, cancel, abort): only a process death leaves it behind.
struct PendingMark(Arc<Engine>);
impl PendingMark {
    fn set(engine: &Arc<Engine>, target: &str) -> Self {
        let v = format!("{}|{}", cl_net::api::now_ms(), target);
        let _ = engine.with_store(|s| cl_store::repo::meta_set(s.conn(), OWN_PENDING_KEY, &v));
        PendingMark(engine.clone())
    }
}
impl Drop for PendingMark {
    fn drop(&mut self) { let _ = self.0.with_store(|s| cl_store::repo::meta_delete(s.conn(), OWN_PENDING_KEY)); }
}

/// What a left-behind [`OWN_PENDING_KEY`] value means now: `Some(device id)` = report "the transfer stopped when Cipherline was closed".
pub(crate) fn interrupted_request(value: Option<&str>, now_ms: i64) -> Option<String> {
    let (ts, dev) = value?.split_once('|')?;
    let ts: i64 = ts.parse().ok()?;
    (!dev.is_empty() && now_ms >= ts && now_ms - ts < OWN_PENDING_REPORT_MS).then(|| dev.to_owned())
}

impl Engine {
    /// At configure (every app start): a request the last process was still running is reported once as `failed` / `interrupted`, so the
    /// person sees why nothing arrived and can ask again. Nothing else is resumed (see [`OWN_PENDING_KEY`]).
    fn near_note_interrupted_request(&self) {
        let Ok(v) = self.meta(OWN_PENDING_KEY) else { return };
        if v.is_none() { return }
        let _ = self.with_store(|s| cl_store::repo::meta_delete(s.conn(), OWN_PENDING_KEY));
        if interrupted_request(v.as_deref(), cl_net::api::now_ms()).is_none() { return }
        if !self.near_is_idle() { return }
        if debug_on() { super::trace("[near] a request for history was interrupted by the app closing"); }
        self.near.state.send_modify(|s| {
            let rev = s.rev + 1;
            *s = NearState { role: Role::OwnReceiver, rev, phase: Phase::Failed, failure: Some("interrupted".into()),
                message: Some("The transfer stopped because Cipherline was closed on this phone. Ask again.".into()),
                ..Default::default() };   // no peer: the apps say "your other device" (the name is not kept across the restart)
        });
    }
}

/// The device that ASKED for the history (the receiver).
async fn run_own_receiver(ctx: Ctx, target: String, mut cmd: mpsc::UnboundedReceiver<NearCommand>, mut ble_rx: mpsc::UnboundedReceiver<String>) {
    let engine = ctx.engine.clone();
    let tune = ctx.cfg.tune;
    let Some(my_device) = engine.device_id() else { return ctx.fail("not_signed_in", "Sign in first.") };
    let conv = match self_conversation(&engine).await { Ok(c) => c, Err(e) => return fail_with(&ctx, e) };
    let out: Arc<dyn own::OwnSend> = ctx.own_send.clone().unwrap_or_else(|| Arc::new(EngineOwnSend { engine: engine.clone(), conversation_id: conv }));
    let (en_priv, en_pub) = keys::generate_keypair();
    let nonce = own::random16();
    let (answer_tx, mut answer_rx) = mpsc::unbounded_channel::<Answer>();
    let (msgs_tx, msgs_rx) = mpsc::unbounded_channel();
    engine.near.inner.lock().unwrap().own = Some(OwnRoute { nonce, peer_device: target.clone(), answer: answer_tx, msgs: msgs_tx });
    ctx.publish(|s| { s.phase = Phase::AwaitingApproval; s.peer = Some(PeerInfo { label: "Your other device".into(), platform: None }); });
    // Is an earlier offer of ours to this holder still unanswered (it can still be on its screen)? Then record this one.
    let earlier_pending = {
        let mut g = engine.near.inner.lock().unwrap();
        let now = cl_net::api::now_ms();
        g.unanswered.retain(|_, t| now - *t < own::HOLDER_SHEET_MS);
        let earlier = g.unanswered.contains_key(&target);
        g.unanswered.insert(target.clone(), now);
        earlier
    };
    out.send(&target, own::offer_content(&en_pub, &nonce));
    let _pending = PendingMark::set(&engine, &target);
    let ans = match tokio::time::timeout(tune.approval_wait + Duration::from_secs(10), answer_rx.recv()).await {
        Ok(Some(a)) => a,
        _ => return ctx.fail("timeout", "Your other device did not answer. Open Cipherline there and try again."),
    };
    engine.near.inner.lock().unwrap().unanswered.remove(&target);
    if ans.declined { return ctx.refuse(own::decline_reason(ans.busy, ans.rev, earlier_pending)); }
    let Some(ea_pub) = ans.e_pub else { return };
    let link_id = own::link_id_for(&my_device);
    let skeys = match keys::session_keys(&en_priv, &ea_pub, &nonce, &link_id) { Ok(k) => k, Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); } };
    let peer = OwnPeer::new(Side::N, &my_device, nonce, &target, skeys.clone(), out, msgs_rx);
    let (pump, mut inbox) = prox::spawn_pump(Peer::Own(peer), Some(status_fn(&ctx)));
    let _notice = { let (e, gen) = (engine.clone(), ctx.gen); prox::CancelNotice::new(&pump, move || e.near_gen_active(gen)) };
    let clock = Clock::new(tune.time_accel);
    let mut env = Env { ctx: &ctx, side: Side::N, link_id, keys: skeys, ble_allowed: false, clock, ble_rx: &mut ble_rx };
    let o = match prox::run(&mut env, &pump, &mut inbox).await {
        Ok(o) => o,
        Err(NearError::PeerAbort(r)) => return abort_outcome(&ctx, &r),
        Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); }
    };
    let ready = match o.method {
        Some(_) => match o.lan { LanLeg::Ready(r) => *r, _ => return ctx.refuse(Refusal::NoProximity) },
        None => { ctx.publish(move |s| { s.hint = o.hint; }); return ctx.refuse(Refusal::NoProximity); }
    };
    ctx.publish(|s| { s.phase = Phase::Transferring; s.proven = Some(Prox::LocalNetwork); s.transfer = Some(TransferProgress::default()); });
    let spool = match Spool::open(&engine, engine.near_spool_dir(&ctx.cfg.work_dir)) { Ok(s) => s, Err(e) => return ctx.fail("storage", &e.to_string()) };
    let cancel = CancelToken::new();
    let pause = xfer::PauseCtl::default();
    let recv = xfer::receive_with_resume(&ctx, ready, &spool, &cancel, &pause);
    tokio::pin!(recv);
    let res = loop {
        tokio::select! {
            r = &mut recv => break r,
            c = cmd.recv() => match c {
                Some(NearCommand::Pause) => pause.pause(),
                Some(NearCommand::Resume) => pause.resume(),
                Some(_) => {}
                None => { cancel.cancel(); }
            }
        }
    };
    match res {
        Ok(s) if s.complete => finish_receive(&ctx, &engine, &spool, Some(true)).await,
        Ok(_) => finish_receive(&ctx, &engine, &spool, Some(false)).await,
        Err(e) => { let keep = spool.keepable(); ctx.publish(move |s| { s.partial = keep; }); let (c, m) = failure_of(&e); ctx.fail(c, m) }
    }
}

/// The device that HOLDS the history (the sender): ask the person first, then answer.
async fn run_own_sender(ctx: Ctx, offer: PendingOffer, mut cmd: mpsc::UnboundedReceiver<NearCommand>, mut ble_rx: mpsc::UnboundedReceiver<String>) {
    let engine = ctx.engine.clone();
    let tune = ctx.cfg.tune;
    let conv = match self_conversation(&engine).await { Ok(c) => c, Err(e) => return fail_with(&ctx, e) };
    let out: Arc<dyn own::OwnSend> = ctx.own_send.clone().unwrap_or_else(|| Arc::new(EngineOwnSend { engine: engine.clone(), conversation_id: conv }));
    let part = tune.part_bytes;
    // L3: an UNSOLICITED offer only gets counts (no sealing, no hashing, no attachment reads, nothing kept); the full export and
    // hashing (`near_prepare`) starts only after the person approved.
    let e2 = engine.clone();
    let mut estimating: Option<JoinHandle<Result<xfer::Estimate>>> = Some(tokio::task::spawn_blocking(move || e2.near_estimate(part)));
    let mut prepared: Option<JoinHandle<Result<Prepared>>> = None;
    let mut ready_prep: Option<Prepared> = None;
    let mut sheet = TransferOffer { available: true, estimating: true, ..Default::default() };
    let peer = PeerInfo { label: engine.near_device_label(&offer.from_device).await, platform: None };
    let show = |ctx: &Ctx, o: &TransferOffer| { let (o, p) = (o.clone(), peer.clone()); ctx.publish(move |s| { s.phase = Phase::AwaitingApproval; s.peer = Some(p); s.offer = Some(o); }); };
    show(&ctx, &sheet);
    let decision = loop {
        tokio::select! {
            p = async { estimating.as_mut().unwrap().await }, if estimating.is_some() => {
                estimating = None;
                if let Ok(Ok(est)) = p { sheet.total_bytes = est.total_bytes; sheet.text_bytes = est.text_bytes; sheet.record_count = est.record_count; sheet.messages = est.messages; sheet.attachments = est.attachments; sheet.attachment_bytes = est.attachment_bytes; }
                sheet.estimating = false;
                show(&ctx, &sheet);
            }
            c = cmd.recv() => match c {
                Some(NearCommand::Approve { include_attachments, .. }) => match { engine.near_set_sheet_from(ctx.gen, None); ctx.biometric("Send your chat history to your other device").await } {
                    BioOutcome::Passed => {
                        // approved: NOW the records are built and hashed (in the background while the proximity proof runs)
                        let e3 = engine.clone();
                        prepared = Some(tokio::task::spawn_blocking(move || e3.near_prepare(part)));
                        break Some(include_attachments);
                    }
                    _ => { engine.near_set_sheet_from(ctx.gen, Some(offer.from_device.clone())); ctx.publish(|s| { s.message = Some("biometric_failed".into()); }); }
                },
                Some(NearCommand::Deny) => { engine.near_set_sheet_from(ctx.gen, None); break None }
                Some(_) => {}
                None => return,
            },
            _ = tokio::time::sleep(tune.approval_wait) => { return ctx.refuse(Refusal::Expired); }
        }
    };
    let (answer_tx, _answer_rx) = mpsc::unbounded_channel::<Answer>();
    let (msgs_tx, msgs_rx) = mpsc::unbounded_channel();
    engine.near.inner.lock().unwrap().own = Some(OwnRoute { nonce: offer.nonce, peer_device: offer.from_device.clone(), answer: answer_tx, msgs: msgs_tx });
    let Some(include_att) = decision else {
        out.send(&offer.from_device, own::answer_content(&offer.nonce, None));
        engine.near.inner.lock().unwrap().cooldown.record_decline(&offer.from_device, cl_net::api::now_ms());
        return ctx.refuse(Refusal::Denied);
    };
    let (ea_priv, ea_pub) = keys::generate_keypair();
    let requester = offer.from_device.clone();
    let link_id = own::link_id_for(&requester);
    let skeys = match keys::session_keys(&ea_priv, &offer.e_pub, &offer.nonce, &link_id) { Ok(k) => k, Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); } };
    out.send(&offer.from_device, own::answer_content(&offer.nonce, Some(&ea_pub)));
    let peer = OwnPeer::new(Side::A, &requester, offer.nonce, &offer.from_device, skeys.clone(), out, msgs_rx);
    let (pump, mut inbox) = prox::spawn_pump(Peer::Own(peer), Some(status_fn(&ctx)));
    let _notice = { let (e, gen) = (engine.clone(), ctx.gen); prox::CancelNotice::new(&pump, move || e.near_gen_active(gen)) };
    let clock = Clock::new(tune.time_accel);
    let mut env = Env { ctx: &ctx, side: Side::A, link_id, keys: skeys, ble_allowed: false, clock, ble_rx: &mut ble_rx };
    let o = match prox::run(&mut env, &pump, &mut inbox).await {
        Ok(o) => o,
        Err(NearError::PeerAbort(r)) => return abort_outcome(&ctx, &r),
        Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); }
    };
    let Some(_) = o.method else {
        let _ = pump.tx.send(Message::abort_no_proximity("skipped", o.lan_cause));
        pump.flush().await;
        ctx.publish(move |s| { s.hint = o.hint; });
        return ctx.refuse(Refusal::NoProximity);
    };
    let LanLeg::Ready(ready) = o.lan else { return ctx.refuse(Refusal::NoProximity) };
    if ready_prep.is_none() { if let Some(h) = prepared.take() { ready_prep = h.await.ok().and_then(|r| r.ok()); } }
    let Some(pr) = ready_prep else { return ctx.fail("storage", "Your history could not be prepared.") };
    ctx.publish(|s| { s.phase = Phase::Transferring; s.proven = Some(Prox::LocalNetwork); s.transfer = Some(TransferProgress { sending: true, ..Default::default() }); });
    let mut source = match pr.source(include_att, ready.endpoint.xfer_key(), tune.part_bytes).await { Ok(s) => s, Err(e) => { let (c, m) = failure_of(&e); return ctx.fail(c, m); } };
    let cancel = CancelToken::new();
    let pause = xfer::PauseCtl::default();
    let send = xfer::send_with_resume(&ctx, *ready, &mut source, &cancel, &pause);
    tokio::pin!(send);
    let res = loop {
        tokio::select! {
            r = &mut send => break r,
            c = cmd.recv() => match c {
                Some(NearCommand::Pause) => pause.pause(),
                Some(NearCommand::Resume) => pause.resume(),
                Some(_) => {}
                None => { cancel.cancel(); }
            }
        }
    };
    match res {
        Ok(_) => ctx.publish(|s| { s.phase = Phase::Done; s.done = Some(DoneSummary::default()); s.transfer = None; }),
        Err(e) => { let (c, m) = failure_of(&e); ctx.fail(c, m) }
    }
}

impl Engine {
    /// A name for one of this account's devices, for the approval sheet ("Dawson's laptop").
    pub(crate) async fn near_device_label(&self, device_id: &str) -> String {
        match self.devices().await {
            // sanitised (L8): the server's name is display text, never trusted as-is
            Ok(list) => list.into_iter().find(|d| d.device_id == device_id).map(|d| own::clean_label(&d.device_name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "Your other device".into()),
            Err(_) => "Your other device".into(),
        }
    }
}

#[allow(dead_code)]
fn _unused(_: oneshot::Sender<()>) {}
