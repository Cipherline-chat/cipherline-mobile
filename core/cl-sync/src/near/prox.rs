//! The proximity procedure (contract section 4), identical for both roles and for the own-device transfer.
//!
//! Bluetooth first (3 s adapter state, 12 s scanning / 20 s advertising), then the local network (a one-time self-signed
//! TLS 1.3 listener or dialer, fingerprint pin, role MAC over the exporter). A (the approving device) decides; a proof counts
//! only when A itself verified it. Neither: A sends `abort { no_proximity }`.
//!
//! The relay is driven by a pump task that owns the [`Peer`], so the Bluetooth leg, the local-network leg and the approval
//! sheet can all talk to the other device at the same time; inbound messages are sorted into typed channels ([`Inbox`]).
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use cl_near::approval::Proximity;
use cl_near::ble::{self, Advertiser, BleProbe, BleRole, BleStatus, Scanner};
use cl_near::lan::{self, LanConn, LanListener};
use cl_near::onlink::{InterfaceProvider, LocalInterface};
use cl_near::proof::ProximityProof;
use cl_near::relay::{Caps, LanOffer, Message, RelayPeer, Side, Who};
use cl_near::keys::SessionKeys;
use cl_near::NearError;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;

use super::http::HttpRelay;
use super::own::OwnPeer;
use super::{needs_of, BleAdapter, Ctx, Hint, LocalNetwork, NResult, NearCaps, NearPlatform, Phase, Prox};

pub(crate) fn near_caps(c: &NearCaps) -> Caps { Caps { os: c.os, kind: if c.phone { cl_near::relay::DeviceKind::Phone } else { cl_near::relay::DeviceKind::Desktop }, ble_adv: c.ble_adv, ble_scan: c.ble_scan, lan_listen: c.lan_listen, lan_dial: c.lan_dial } }

/// The two ways to talk to the other device: the link relay (sign-in) or the own-device control messages (settings transfer).
pub(crate) enum Peer {
    Http(RelayPeer<HttpRelay>),
    Own(OwnPeer),
}

impl Peer {
    pub async fn send(&mut self, m: &Message) -> NResult<()> {
        match self { Peer::Http(p) => p.send(m).await, Peer::Own(p) => p.send(m).await }
    }
    pub async fn recv(&mut self, t: Duration) -> NResult<Message> {
        match self { Peer::Http(p) => p.recv(t).await, Peer::Own(p) => p.recv(t).await }
    }
    pub fn keys(&self) -> SessionKeys {
        match self { Peer::Http(p) => p.session().keys().clone(), Peer::Own(p) => p.keys().clone() }
    }
}

/// Inbound messages by kind. The LAN legs take `lan` out and own it.
/// A peer's `abort`: one of the closed reasons plus, for `no_proximity`, what each proof said (contract 11.3).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AbortInfo { pub reason: String, pub ble: Option<String>, pub lan: Option<String> }

pub(crate) struct Inbox {
    pub caps: mpsc::UnboundedReceiver<(Caps, Who)>,
    pub ble_heard: mpsc::UnboundedReceiver<[u8; 32]>,
    /// `ble_ack` from the advertiser (L1): the only thing a scanning approver accepts as the Bluetooth proof.
    pub ble_ack: mpsc::UnboundedReceiver<[u8; 32]>,
    /// `ble_result` from the verifier of the Bluetooth proof (contract 11.4).
    pub ble_result: mpsc::UnboundedReceiver<(bool, Option<String>)>,
    pub abort: mpsc::UnboundedReceiver<AbortInfo>,
    pub lan: Option<LanInbox>,
}

pub(crate) struct LanInbox {
    pub offer: mpsc::UnboundedReceiver<LanOffer>,
}

/// Messages to the peer and the pump's death notice (the relay failed for good: the session is gone, the network is down).
/// The sending half: counts what was queued so [`Pump::flush`] can wait for it to reach the relay.
#[derive(Clone)]
pub(crate) struct PumpTx { tx: mpsc::UnboundedSender<Message>, queued: Arc<std::sync::atomic::AtomicU64> }

impl PumpTx {
    pub fn send(&self, m: Message) -> std::result::Result<(), mpsc::error::SendError<Message>> {
        self.queued.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.tx.send(m)
    }
}

pub(crate) struct Pump {
    pub tx: PumpTx,
    queued: Arc<std::sync::atomic::AtomicU64>,
    sent: Arc<std::sync::atomic::AtomicU64>,
    pub dead: watch::Receiver<Option<String>>,
    handle: JoinHandle<()>,
}

impl Pump {
    /// Wait (bounded) until every queued message was posted: dropping the pump aborts its task, so a side that is about to finish must flush.
    pub async fn flush(&self) {
        let end = tokio::time::Instant::now() + Duration::from_secs(5);
        while self.sent.load(std::sync::atomic::Ordering::SeqCst) < self.queued.load(std::sync::atomic::Ordering::SeqCst) && tokio::time::Instant::now() < end && self.dead.borrow().is_none() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        // A message queued a moment ago (the cancel notice, see [`CancelNotice`]) gets a short grace period to reach the peer: aborting
        // the task at once would drop it, and the other device would wait for a peer that is gone.
        if self.sent.load(std::sync::atomic::Ordering::SeqCst) < self.queued.load(std::sync::atomic::Ordering::SeqCst) && self.dead.borrow().is_none() {
            if let Ok(rt) = tokio::runtime::Handle::try_current() {
                let (h, sent, queued) = (self.handle.abort_handle(), self.sent.clone(), self.queued.clone());
                rt.spawn(async move {
                    let end = tokio::time::Instant::now() + Duration::from_secs(2);
                    while sent.load(std::sync::atomic::Ordering::SeqCst) < queued.load(std::sync::atomic::Ordering::SeqCst) && tokio::time::Instant::now() < end { tokio::time::sleep(Duration::from_millis(20)).await; }
                    h.abort();
                });
                return;
            }
        }
        self.handle.abort();
    }
}

/// Tells the other device when this side's own-device session is cut short from outside (the person pressed Cancel, a new request
/// replaced it, the service was stopped): the session task is aborted at its next await, so nothing it would have said runs. Declare it
/// AFTER the pump (it drops first). It stays silent when the session ran to its own end (`still_current` is true then), and a killed
/// process cannot say anything at all: the other device must cope with that on its own (holder: a re-ask from the same device replaces
/// the stale session).
pub(crate) struct CancelNotice { tx: PumpTx, still_current: Box<dyn Fn() -> bool + Send + Sync> }

impl CancelNotice {
    pub fn new(pump: &Pump, still_current: impl Fn() -> bool + Send + Sync + 'static) -> Self { Self { tx: pump.tx.clone(), still_current: Box::new(still_current) } }
}

impl Drop for CancelNotice {
    fn drop(&mut self) {
        if !(self.still_current)() { let _ = self.tx.send(Message::abort("cancelled")); }
    }
}

/// Start the pump over an established (hello / hello_ack done) peer.
/// `on_status`: called with `(stage, proximity)` for every informational `status` from the peer (contract 11.17). It never unlocks anything.
pub(crate) type StatusFn = Arc<dyn Fn(String, Option<String>) + Send + Sync>;

pub(crate) fn spawn_pump(mut peer: Peer, on_status: Option<StatusFn>) -> (Pump, Inbox) {
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<Message>();
    let (caps_tx, caps_rx) = mpsc::unbounded_channel();
    let (heard_tx, heard_rx) = mpsc::unbounded_channel();
    let (ack_tx, ack_rx) = mpsc::unbounded_channel();
    let (abort_tx, abort_rx) = mpsc::unbounded_channel();
    let (bres_tx, bres_rx) = mpsc::unbounded_channel();
    let (offer_tx, offer_rx) = mpsc::unbounded_channel();
    let (dead_tx, dead_rx) = watch::channel(None);
    let queued = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sent = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sent2 = sent.clone();
    let handle = tokio::spawn(async move {
        let mut backlog: VecDeque<Message> = VecDeque::new();
        // F9: a session has ONE `lan_offer`. A second (a hostile or buggy peer retrying with other addresses / ports) is dropped here, so the
        // offer a dialer acts on is the first one and the peer cannot use repeated offers to probe the dialer's network.
        let mut offer_seen = false;
        loop {
            while let Some(m) = backlog.pop_front() {
                if super::debug_on() { eprintln!("[pump] send {m:?}"); }
                if let Err(e) = peer.send(&m).await { if super::debug_on() { eprintln!("[pump] send failed {e:?}"); } let _ = dead_tx.send(Some(e.to_string())); return; }
                sent2.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }
            tokio::select! {
                biased;
                m = out_rx.recv() => match m { Some(m) => { backlog.push_back(m); continue; } None => return },
                r = peer.recv(Duration::from_millis(250)) => { { if super::debug_on() { if let Ok(m) = &r { eprintln!("[pump] recv {m:?}"); } } match r {
                    Ok(m @ Message::Caps { .. }) => match m.caps_checked() {
                        Ok(c) => { let who = m.who().unwrap_or_default(); let _ = caps_tx.send((c, who)); }
                        // contract section 10: a `caps` without a known `kind` is a protocol error: abort the session
                        Err(e) => { let _ = peer.send(&Message::abort("error")).await; let _ = dead_tx.send(Some(e.to_string())); return; }
                    },
                    Ok(Message::BleHeard { mac }) => {
                        let raw = cl_crypto::encoding::from_b64_node(&mac);
                        if let Ok(a) = <[u8; 32]>::try_from(raw.as_slice()) { let _ = heard_tx.send(a); }
                    }
                    Ok(Message::BleAck { mac }) => {
                        let raw = cl_crypto::encoding::from_b64_node(&mac);
                        if let Ok(a) = <[u8; 32]>::try_from(raw.as_slice()) { let _ = ack_tx.send(a); }
                    }
                    Ok(m @ Message::LanOffer { .. }) => { if !offer_seen { if let Ok(o) = m.lan_offer_typed() { offer_seen = true; let _ = offer_tx.send(o); } } }
                    Ok(m @ Message::Abort { .. }) => {
                        let (r, b, l) = m.abort_reason().map(|(r, b, l)| (r.to_owned(), b.map(str::to_owned), l.map(str::to_owned))).unwrap_or_default();
                        let _ = abort_tx.send(AbortInfo { reason: r, ble: b, lan: l });
                    }
                    Ok(Message::BleResult { ok, cause }) => { let _ = bres_tx.send((ok, cause)); }
                    Ok(Message::Status { stage, proximity }) => { if let Some(f) = &on_status { f(stage, proximity); } }
                    // ble_start (A announces who advertises: the plan is derived from the caps on both sides), lan_result,
                    // a stray hello_ack: nothing to do.
                    Ok(_) => {}
                    Err(NearError::Timeout(_)) => {}
                    Err(e) => { if super::debug_on() { eprintln!("[pump] recv failed {e:?}"); } let _ = dead_tx.send(Some(e.to_string())); return; }
                } } }
            }
        }
    });
    (Pump { tx: PumpTx { tx: out_tx, queued: queued.clone() }, queued, sent, dead: dead_rx, handle }, Inbox { caps: caps_rx, ble_heard: heard_rx, ble_ack: ack_rx, ble_result: bres_rx, abort: abort_rx, lan: Some(LanInbox { offer: offer_rx }) })
}

/// `InterfaceProvider` over the platform's current interface list (asked fresh every time: Wi-Fi comes and goes).
pub(crate) struct PlatformIfaces(pub Arc<dyn NearPlatform>);

impl InterfaceProvider for PlatformIfaces {
    fn interfaces(&self) -> Vec<LocalInterface> {
        self.0.interfaces().into_iter().map(|i| LocalInterface::new(i.index, i.name, i.addr, i.prefix_len)).collect()
    }
}

// ── the local-network leg ───────────────────────────────────────────────────────────────────

/// F9: the only failure reason a local-network attempt reports to the other device. The cause behind it (refused connection, timeout, an
/// address that is not on-link, a closed port, a bad certificate pin) says what is listening on this device's network, so it is never sent.
pub(crate) const LAN_FAILURE_TO_PEER: &str = "not_found";

/// What survives the first connection so a dropped transfer can reconnect (contract section 10: the listener keeps its
/// certificate and port, both sides keep `K_lan`, a resumed connection repeats the 4.2 exchange).
pub(crate) struct LanEndpoint {
    link_id: String,
    keys: SessionKeys,
    platform: Arc<dyn NearPlatform>,
    listener: Option<Arc<LanListener>>,
    offer: Option<LanOffer>,
    ctx_policy: lan::LanPolicy,
    timeouts: lan::LanTimeouts,
    wait: Duration,
}

impl LanEndpoint {
    pub async fn reconnect(&self) -> NResult<LanConn> {
        match (&self.listener, &self.offer) {
            (Some(l), _) => l.accept(self.wait).await,
            (None, Some(o)) => lan::dial(o, &self.keys, &self.link_id, &PlatformIfaces(self.platform.clone()), self.ctx_policy, self.timeouts).await,
            _ => Err(NearError::Transport("no local-network endpoint".into())),
        }
    }
    pub fn is_listener(&self) -> bool { self.listener.is_some() }
    /// `K_xfer` of this session (contract 11.15): the raw container key of the transfer.
    pub fn xfer_key(&self) -> [u8; 32] { *self.keys.xfer }
}

pub(crate) struct LanReady {
    pub endpoint: LanEndpoint,
    pub conn: LanConn,
}

pub(crate) enum LanLeg {
    None,
    Pending(super::Task<NResult<LanReady>>),
    Ready(Box<LanReady>),
    Failed,
}

impl LanLeg {
    pub fn is_pending(&self) -> bool { matches!(self, LanLeg::Pending(_)) }
}

struct LanArgs {
    listener: Side,
    side: Side,
    keys: SessionKeys,
    link_id: String,
    platform: Arc<dyn NearPlatform>,
    tx: PumpTx,
    inbox: LanInbox,
    policy: lan::LanPolicy,
    timeouts: lan::LanTimeouts,
    wait: Duration,
}

async fn lan_leg(mut a: LanArgs) -> NResult<LanReady> {
    let ifaces: Arc<dyn InterfaceProvider> = Arc::new(PlatformIfaces(a.platform.clone()));
    if a.listener == a.side {
        let l = LanListener::bind(&a.keys, &a.link_id, ifaces, a.policy, a.timeouts).await?;
        let offer = l.offer();
        // No usable address (not on Wi-Fi): there is nothing to offer, and an empty offer is not a valid message.
        if offer.addrs.is_empty() { return Err(NearError::OffLink("no local address to offer".into())); }
        a.tx.send(Message::lan_offer(&offer)).map_err(|_| NearError::Transport("relay closed".into()))?;
        let conn = l.accept(a.wait).await?;
        let endpoint = LanEndpoint { link_id: a.link_id, keys: a.keys, platform: a.platform, listener: Some(Arc::new(l)), offer: None, ctx_policy: a.policy, timeouts: a.timeouts, wait: a.wait };
        Ok(LanReady { endpoint, conn })
    } else {
        let offer = match tokio::time::timeout(a.wait, a.inbox.offer.recv()).await {
            Ok(Some(o)) => o,
            Ok(None) => return Err(NearError::Transport("relay closed".into())),
            Err(_) => return Err(NearError::Timeout("lan_offer")),
        };
        match lan::dial(&offer, &a.keys, &a.link_id, &*ifaces, a.policy, a.timeouts).await {
            Ok(conn) => {
                let endpoint = LanEndpoint { link_id: a.link_id, keys: a.keys, platform: a.platform, listener: None, offer: Some(offer), ctx_policy: a.policy, timeouts: a.timeouts, wait: a.wait };
                Ok(LanReady { endpoint, conn })
            }
            Err(e) => {
                // F9: whatever went wrong locally (refused port, off-link address, refused connection, timeout, bad pin), the peer is told ONE thing.
                if super::debug_on() { eprintln!("[near] lan dial failed: {e:?}"); }
                let _ = a.tx.send(Message::lan_result(false, Some(LAN_FAILURE_TO_PEER)));
                Err(e)
            }
        }
    }
}

// ── the whole procedure ─────────────────────────────────────────────────────────────────────

pub(crate) struct ProxOutcome {
    /// What was proven from this side (`None`: neither worked).
    pub method: Option<Proximity>,
    /// A only: the proof its approval signature is built from (Bluetooth, or taken from the authenticated LAN connection).
    pub proof: Option<ProximityProof>,
    pub hint: Option<Hint>,
    pub lan: LanLeg,
    /// F9: the approver does NOT dial (or open its listener) before its sheet is on screen. After a Bluetooth proof the local-network leg is
    /// left for the caller to start, with this side's role in it ([`spawn_lan`]); `None` = nothing deferred.
    pub lan_deferred: Option<Side>,
    pub peer_caps: Caps,
    /// What the other device says about itself inside the sealed channel (contract 11.2).
    pub peer: Who,
    /// Per-proof outcome for an `abort { no_proximity }` and the refusal screen (contract 11.3).
    pub ble_cause: &'static str,
    pub lan_cause: &'static str,
}

pub(crate) struct Env<'a> {
    pub ctx: &'a Ctx,
    pub side: Side,
    pub link_id: String,
    pub keys: SessionKeys,
    pub ble_allowed: bool,
    pub clock: super::Clock,
    pub ble_rx: &'a mut mpsc::UnboundedReceiver<String>,
}

fn ble_hint(a: BleAdapter) -> Option<Hint> {
    match a { BleAdapter::Off => Some(Hint::BluetoothOff), BleAdapter::Denied | BleAdapter::DeniedPermanently => Some(Hint::BluetoothDenied), BleAdapter::Unsupported => Some(Hint::BluetoothUnavailable), _ => None }
}

struct BleResult { proven: bool, proof: Option<ProximityProof>, hint: Option<Hint>, cause: &'static str }

fn ble_causes() -> &'static [&'static str] { &cl_near::relay::BLE_CAUSES }

fn ble_cause(a: BleAdapter) -> &'static str {
    match a { BleAdapter::Off => "off", BleAdapter::Denied | BleAdapter::DeniedPermanently => "denied", BleAdapter::Unsupported => "no_adapter", _ => "not_found" }
}

async fn ble_leg(env: &mut Env<'_>, pump: &Pump, inbox: &mut Inbox, advertiser: Side) -> NResult<BleResult> {
    let role = if advertiser == env.side { BleRole::Advertise } else { BleRole::Scan };
    let platform = env.ctx.platform.clone();
    let mut probe = BleProbe::new(role, env.clock.now());
    let (mut started, mut hint, mut cause) = (false, None, "not_found");
    let mut adv = Advertiser::new();
    // L1: nonces this (scanning) side has heard and answered, waiting for the advertiser's `ble_ack`. A stranger's random advertisement passes the
    // 32-bit tag once in 2^32, so a heard UUID alone is never the proof; the ack, which needs K and the advertised nonce, is. Capped: every
    // `ble_heard` costs one of the session's 32 relay messages.
    let mut heard: Vec<[u8; 12]> = vec![];
    let mut dead = pump.dead.clone();
    let mut tick = tokio::time::interval(Duration::from_millis(50));
    // The owner's rule: when Bluetooth is denied or off, the person is told it is needed and given a bounded chance to fix it (`needs`, then
    // `permission_grace`); `near_skip_bluetooth` or the grace running out falls through to the local network as contract 4.1 says.
    let grace = env.ctx.cfg.tune.permission_grace;
    let mut held: Option<tokio::time::Instant> = None;
    let mut said_hint: Option<Hint> = None;
    let result = loop {
        tokio::select! {
            _ = tick.tick() => {
                let now = env.clock.now();
                let adapter = platform.ble_adapter();
                let fixable = matches!(adapter, BleAdapter::Denied | BleAdapter::DeniedPermanently | BleAdapter::Off);
                if fixable && !grace.is_zero() && !env.ctx.engine.near.skip_ble.load(std::sync::atomic::Ordering::SeqCst) && held.get_or_insert_with(tokio::time::Instant::now).elapsed() < grace && !started {
                    // Waiting for a fix: say what, keep the probe's adapter clock stopped.
                    hint = ble_hint(adapter);
                    env.ctx.engine.near_publish_needs(env.ctx.gen, needs_of(adapter, *env.ctx.engine.near.local_net.lock().unwrap()));
                    if hint != said_hint { said_hint = hint; env.ctx.publish(move |s| s.hint = hint); }
                    continue;
                }
                if held.take().is_some() && adapter == BleAdapter::Usable {
                    // The person fixed it: a fresh probe (its 3 s adapter clock started now), and the pop-up goes away.
                    probe = BleProbe::new(role, now);
                    env.ctx.engine.near_publish_needs(env.ctx.gen, needs_of(adapter, *env.ctx.engine.near.local_net.lock().unwrap()));
                    env.ctx.publish(|s| s.hint = None);
                    hint = None;
                    said_hint = None;
                }
                match adapter {
                    BleAdapter::Usable => {
                        probe.adapter_state(true, now);
                        if !started {
                            started = true;
                            match role {
                                BleRole::Advertise => { let (_, u) = adv.next_advert(&env.keys); platform.ble_advertise_start(&ble::uuid_string(&u)); }
                                BleRole::Scan => platform.ble_scan_start(),
                            }
                        }
                    }
                    BleAdapter::Unknown => {}
                    other => { hint = ble_hint(other); cause = ble_cause(other); probe.adapter_state(false, now); }
                }
                if let BleStatus::FellThrough(_) = probe.tick(now) { break Ok(BleResult { proven: false, proof: None, hint, cause }); }
            }
            uuid = env.ble_rx.recv(), if started && role == BleRole::Scan => {
                let Some(uuid) = uuid else { break Err(NearError::Transport("closed".into())) };
                let Some(raw) = ble::parse_uuid(&uuid) else { continue };
                if let Some((r, mac)) = Scanner::new(&env.keys).on_uuid(&raw) {
                    if heard.contains(&r) || heard.len() >= 4 { continue; }
                    heard.push(r);
                    let _ = pump.tx.send(Message::ble_heard(&mac));
                    if env.side != Side::A {
                        // N, scanning: A (the advertiser) verifies the heard MAC itself, which needs K and the nonce. N just did its part.
                        probe.proof();
                        break Ok(BleResult { proven: true, proof: None, hint: None, cause: "ok" });
                    }
                    // A, scanning: keep going (the scan cap still applies) until the advertiser's ack proves the UUID was the real one.
                }
            }
            ack = inbox.ble_ack.recv(), if started && role == BleRole::Scan && env.side == Side::A => {
                let Some(ack) = ack else { break Err(NearError::Transport("closed".into())) };
                let sc = Scanner::new(&env.keys);
                if let Some(p) = heard.iter().find_map(|r| sc.prove_ack(&env.link_id, r, &ack)) {
                    probe.proof();
                    break Ok(BleResult { proven: true, proof: Some(p), hint: None, cause: "ok" });
                }
            }
            mac = inbox.ble_heard.recv(), if started && role == BleRole::Advertise => {
                let Some(mac) = mac else { break Err(NearError::Transport("closed".into())) };
                // L1: answer a genuine `ble_heard` with the ack; a MAC that does not verify against OUR nonces gets nothing.
                if let Some(ack) = adv.ack_for_heard(&env.keys, &mac) { let _ = pump.tx.send(Message::ble_ack(&ack)); }
                if env.side == Side::A {
                    if let Some(p) = adv.prove_heard(&env.keys, &env.link_id, &mac) { probe.proof(); break Ok(BleResult { proven: true, proof: Some(p), hint: None, cause: "ok" }); }
                } else if adv.verify_heard(&env.keys, &mac) {
                    probe.proof();
                    break Ok(BleResult { proven: true, proof: None, hint: None, cause: "ok" });
                }
            }
            // Contract 11.4: A, the verifier, says as soon as it knows, so the advertiser does not wait out its cap.
            r = inbox.ble_result.recv(), if env.side == Side::N => {
                let Some((ok, c)) = r else { break Err(NearError::Transport("closed".into())) };
                let c = c.as_deref().and_then(|c| ble_causes().iter().find(|x| **x == c).copied()).unwrap_or("not_found");
                break Ok(BleResult { proven: ok, proof: None, hint: None, cause: if ok { "ok" } else { c } });
            }
            Some(r) = inbox.abort.recv() => { break Err(NearError::PeerAbort(abort_text(Some(r)))); }
            _ = dead.changed() => { break Err(NearError::Transport(dead.borrow().clone().unwrap_or_else(|| "relay closed".into()))); }
        }
    };
    platform.ble_advertise_stop();
    platform.ble_scan_stop();
    result
}

pub(crate) fn spawn_lan(env: &mut Env<'_>, pump: &Pump, inbox: &mut Inbox, listener: Side) -> LanLeg {
    let Some(lan_in) = inbox.lan.take() else { return LanLeg::None };
    let t = &env.ctx.cfg.tune;
    LanLeg::Pending(super::Task::spawn(lan_leg(LanArgs {
        listener, side: env.side, keys: env.keys.clone(), link_id: env.link_id.clone(), platform: env.ctx.platform.clone(),
        tx: pump.tx.clone(), inbox: lan_in, policy: t.lan_policy, timeouts: t.lan, wait: t.lan_wait,
    })))
}

/// Run caps, the Bluetooth leg and the local-network leg. Returns when this side has a verdict; a LAN leg started for the
/// transfer after a Bluetooth proof keeps running in the background (`ProxOutcome::lan`).
pub(crate) async fn run(env: &mut Env<'_>, pump: &Pump, inbox: &mut Inbox) -> NResult<ProxOutcome> {
    let tune = env.ctx.cfg.tune;
    let my_caps = near_caps(&env.ctx.cfg.caps);
    let mut my = my_caps;
    if !env.ble_allowed { my.ble_adv = false; my.ble_scan = false; }
    let first = if env.ble_allowed && (my.ble_adv || my.ble_scan) { Prox::Bluetooth } else { Prox::LocalNetwork };
    env.ctx.publish(move |s| { s.phase = Phase::Negotiating; s.checking = Some(first); s.hint = None; });
    let mine = Who { label: env.ctx.engine.cfg.device_name.clone(), platform: env.ctx.engine.cfg.api.platform.clone() };
    pump.tx.send(Message::caps_full(&my, &mine)).map_err(|_| NearError::Transport("relay closed".into()))?;
    let mut dead = pump.dead.clone();
    let (theirs, their_who) = tokio::select! {
        c = tokio::time::timeout(tune.caps_timeout, inbox.caps.recv()) => match c { Ok(Some(c)) => c, Ok(None) => return Err(NearError::Transport("closed".into())), Err(_) => return Err(NearError::Timeout("caps")) },
        Some(r) = inbox.abort.recv() => return Err(NearError::PeerAbort(abort_text(Some(r)))),
        _ = dead.changed() => return Err(NearError::Transport(dead.borrow().clone().unwrap_or_default())),
    };
    { let w = Who { label: their_who.label.clone(), platform: their_who.platform.clone() }; env.ctx.publish(move |s| { s.peer = Some(super::PeerInfo { label: w.label, platform: if w.platform.is_empty() { None } else { Some(w.platform) } }); }); }
    let (a_caps, n_caps) = if env.side == Side::A { (my, theirs) } else { (theirs, my) };
    let plan = ble::plan(&a_caps, &n_caps, env.ctx.cfg.caps.concurrent);
    let ble_plan = plan.ble.filter(|_| env.ble_allowed);
    let lan_listener = plan.lan.map(|p| p.listener);

    if let (Side::A, Some(b)) = (env.side, ble_plan) { let _ = pump.tx.send(Message::ble_start(b.advertiser)); }

    let mut lan = LanLeg::None;
    if plan.concurrent { if let Some(l) = lan_listener { lan = spawn_lan(env, pump, inbox, l); } }

    let mut hint = None;
    let (mut ble_c, mut lan_c) = (if ble_plan.is_some() { "not_found" } else { "skipped" }, "skipped");
    if let Some(b) = ble_plan {
        env.ctx.publish(|s| { s.phase = Phase::ProvingBle; s.checking = Some(Prox::Bluetooth); });
        if env.side == Side::A { let _ = pump.tx.send(Message::status("checking_ble", None)); }
        let r = ble_leg(env, pump, inbox, b.advertiser).await?;
        hint = r.hint;
        ble_c = r.cause;
        // Contract 11.4: the verifier of the Bluetooth proof (A) reports as soon as it knows.
        if env.side == Side::A { let _ = pump.tx.send(Message::ble_result(r.proven, (!r.proven).then_some(r.cause))); if r.proven { let _ = pump.tx.send(Message::status("proof_ok", Some("ble"))); } }
        if r.proven {
            // F9: the new device starts its local-network leg at once (it only dials what A offers, or listens); the APPROVER defers it until its
            // sheet is on screen, so nothing it dials or opens before the person has seen who is asking.
            let mut deferred = None;
            if matches!(lan, LanLeg::None) { if let Some(l) = lan_listener { if env.side == Side::A { deferred = Some(l); } else { lan = spawn_lan(env, pump, inbox, l); } } }
            return Ok(ProxOutcome { method: Some(Proximity::Ble), proof: r.proof, hint: None, lan, lan_deferred: deferred, peer_caps: theirs, peer: their_who, ble_cause: "ok", lan_cause: "skipped" });
        }
    }

    // Bluetooth did not work (or there is none): the local network is the proof.
    let Some(l) = lan_listener else {
        return Ok(ProxOutcome { method: None, proof: None, hint: hint.or(Some(Hint::SameNetwork)), lan: LanLeg::None, lan_deferred: None, peer_caps: theirs, peer: their_who, ble_cause: ble_c, lan_cause: "skipped" });
    };
    env.ctx.publish(move |s| { s.phase = Phase::ProvingLan; s.checking = Some(Prox::LocalNetwork); s.hint = hint; });
    if env.side == Side::A { let _ = pump.tx.send(Message::status("checking_lan", None)); }
    // The platform says the local network is refused: this is now the only proof left, so tell the person and give them a bounded chance to allow it
    // (`near_set_local_network("granted")` ends the wait and the check goes on without a restart).
    if !tune.permission_grace.is_zero() && matches!(lan, LanLeg::None) {
        let deadline = tokio::time::Instant::now() + tune.permission_grace;
        let denied = |e: &Env<'_>| matches!(*e.ctx.engine.near.local_net.lock().unwrap(), LocalNetwork::Denied | LocalNetwork::DeniedPermanently);
        while denied(env) && tokio::time::Instant::now() < deadline {
            env.ctx.engine.near_publish_needs(env.ctx.gen, needs_of(BleAdapter::Usable, *env.ctx.engine.near.local_net.lock().unwrap()));
            if let Ok(r) = inbox.abort.try_recv() { return Err(NearError::PeerAbort(abort_text(Some(r)))); }
            if dead.has_changed().unwrap_or(true) { return Err(NearError::Transport(dead.borrow().clone().unwrap_or_default())); }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        env.ctx.engine.near_publish_needs(env.ctx.gen, needs_of(BleAdapter::Usable, *env.ctx.engine.near.local_net.lock().unwrap()));
    }
    if matches!(lan, LanLeg::None) { lan = spawn_lan(env, pump, inbox, l); }
    let LanLeg::Pending(h) = lan else { return Ok(ProxOutcome { method: None, proof: None, hint: Some(Hint::SameNetwork), lan: LanLeg::Failed, lan_deferred: None, peer_caps: theirs, peer: their_who, ble_cause: ble_c, lan_cause: env.ctx.engine.near_lan_cause() }) };
    let mut h = h;
    let joined = tokio::select! {
        j = &mut h => j,
        Some(r) = inbox.abort.recv() => { h.abort(); return Err(NearError::PeerAbort(abort_text(Some(r)))); }
        _ = dead.changed() => { h.abort(); return Err(NearError::Transport(dead.borrow().clone().unwrap_or_default())); }
    };
    match joined {
        Ok(Ok(ready)) => {
            let proof = ready.conn.proof();
            if env.side == Side::A { let _ = pump.tx.send(Message::status("proof_ok", Some("lan"))); }
            Ok(ProxOutcome { method: Some(Proximity::Lan), proof: (env.side == Side::A).then_some(proof), hint: None, lan: LanLeg::Ready(Box::new(ready)), lan_deferred: None, peer_caps: theirs, peer: their_who, ble_cause: ble_c, lan_cause: "ok" })
        }
        _ => { lan_c = env.ctx.engine.near_lan_cause(); Ok(ProxOutcome { method: None, proof: None, hint: hint.or(Some(Hint::SameNetwork)), lan: LanLeg::Failed, lan_deferred: None, peer_caps: theirs, peer: their_who, ble_cause: ble_c, lan_cause: lan_c }) }
    }
}

/// `reason[:ble[:lan]]`, the form a peer's `abort` travels in inside `NearError::PeerAbort`.
pub(crate) fn abort_text(a: Option<AbortInfo>) -> String {
    let a = a.unwrap_or_default();
    match (&a.ble, &a.lan) { (None, None) => a.reason, (b, l) => format!("{}:{}:{}", a.reason, b.as_deref().unwrap_or("skipped"), l.as_deref().unwrap_or("skipped")) }
}

/// The `abort` to send for a refusal.
pub(crate) fn no_proximity_abort(o: &ProxOutcome) -> Message { Message::abort_no_proximity(o.ble_cause, o.lan_cause) }
