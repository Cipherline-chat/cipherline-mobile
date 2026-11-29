//! Whole-flow tests against the in-process fake of the server's near routes (`fake.rs`). Real engines, real HTTP to the fake,
//! real TLS on loopback for the LAN leg, real transfer; only the radios, the biometric and the server are faked.
//!
//! Every test takes `LOCK`: the new device's session state lives in `link.rs`'s process-wide slot, so two sessions in one
//! process would collide (a production device runs one at a time).
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cl_store::repo;
use serde_json::json;

use super::fake::FakeServer;
use super::own::OwnSend;
use super::*;
use crate::engine::{keys as k, Engine, EngineConfig};

static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const USER: &str = "uuuuuuuu-0000-0000-0000-000000000001";
const NOW: i64 = 1_800_000_000_000;

// ── the radio medium, the platform and the rig ─────────────────────────────────────────────

#[derive(Default)]
pub(crate) struct Radio { adv: Mutex<Vec<(usize, String)>> }

pub(crate) struct TPlatform {
    id: usize,
    radio: Arc<Radio>,
    ble: Mutex<BleAdapter>,
    pub(crate) engine: Mutex<Option<std::sync::Weak<Engine>>>,
    bio: Mutex<BioOutcome>,
    scanning: Arc<AtomicBool>,
    asked_bio: Mutex<Vec<String>>,
    /// What the biometric prompt SAID (the device name in it is what the person reads).
    asked_reasons: Mutex<Vec<String>>,
    scans_started: Mutex<u32>,
}

impl TPlatform {
    pub(crate) fn new(id: usize, radio: Arc<Radio>, ble: BleAdapter) -> Arc<Self> {
        Arc::new(Self { id, radio, ble: Mutex::new(ble), engine: Mutex::new(None), bio: Mutex::new(BioOutcome::Passed), scanning: Arc::new(AtomicBool::new(false)), asked_bio: Mutex::new(vec![]), asked_reasons: Mutex::new(vec![]), scans_started: Mutex::new(0) })
    }
    fn eng(&self) -> Option<Arc<Engine>> { self.engine.lock().unwrap().as_ref().and_then(|w| w.upgrade()) }
}

impl NearPlatform for TPlatform {
    fn ble_adapter(&self) -> BleAdapter { *self.ble.lock().unwrap() }
    fn ble_advertise_start(&self, uuid: &str) { self.radio.adv.lock().unwrap().push((self.id, uuid.to_owned())); }
    fn ble_advertise_stop(&self) { self.radio.adv.lock().unwrap().retain(|(i, _)| *i != self.id); }
    fn ble_scan_start(&self) {
        *self.scans_started.lock().unwrap() += 1;
        self.scanning.store(true, Ordering::SeqCst);
        let (radio, id, flag, me) = (self.radio.clone(), self.id, self.scanning.clone(), self.engine.lock().unwrap().clone());
        std::thread::spawn(move || {
            while flag.load(Ordering::SeqCst) {
                let seen: Vec<String> = radio.adv.lock().unwrap().iter().filter(|(i, _)| *i != id).map(|(_, u)| u.clone()).collect();
                if let Some(e) = me.as_ref().and_then(|w| w.upgrade()) { for u in seen { e.near_ble_seen(&u); } }
                // a foreign advertisement that is not ours
                if let Some(e) = me.as_ref().and_then(|w| w.upgrade()) { e.near_ble_seen("0000180f-0000-1000-8000-00805f9b34fb"); }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
    }
    fn ble_scan_stop(&self) { self.scanning.store(false, Ordering::SeqCst); }
    fn interfaces(&self) -> Vec<NetIface> { vec![] }
    fn request_biometric(&self, request_id: &str, reason: &str) {
        self.asked_bio.lock().unwrap().push(request_id.to_owned());
        self.asked_reasons.lock().unwrap().push(reason.to_owned());
        let (e, outcome, id) = (self.eng(), *self.bio.lock().unwrap(), request_id.to_owned());
        std::thread::spawn(move || { if let Some(e) = e { e.near_biometric_result(&id, outcome); } });
    }
}

struct Dev {
    e: Arc<Engine>,
    p: Arc<TPlatform>,
    dir: Arc<tempfile::TempDir>,
    device: String,
}

/// A test ends with every session of its devices cancelled: a leftover new-device task would keep polling the process-wide sign-in slot
/// (`link.rs`) and corrupt the NEXT test.
impl Drop for Dev { fn drop(&mut self) { self.e.near_cancel(); } }

pub(crate) fn phone(ble: bool, lan: bool) -> NearCaps { NearCaps { phone: true, os: cl_near::relay::Os::Android, ble_adv: ble, ble_scan: ble, lan_listen: lan, lan_dial: lan, concurrent: false } }
fn desktop(lan: bool) -> NearCaps { NearCaps { phone: false, os: cl_near::relay::Os::Linux, ble_adv: false, ble_scan: false, lan_listen: lan, lan_dial: lan, concurrent: false } }

fn tune() -> NearTuning {
    NearTuning {
        relay_poll: Duration::from_millis(15), session_poll: Duration::from_millis(40), invite_poll: Duration::from_millis(40),
        hello_timeout: Duration::from_secs(6), caps_timeout: Duration::from_secs(6), lan_wait: Duration::from_secs(12),
        approval_wait: Duration::from_secs(30), step_timeout: Duration::from_secs(10), part_bytes: 4096, resume_attempts: 4,
        expiry_margin: Duration::from_millis(200), permission_grace: Duration::ZERO, pin_retry: Duration::from_millis(120), ..NearTuning::default()
    }.allow_loopback()
}

fn engine(url: &str, ws: &str, dir: &std::path::Path) -> Arc<Engine> { engine_db(url, ws, dir, None) }

/// `db`: a database file, so a second engine over the same file is "the app restarted".
fn engine_db(url: &str, ws: &str, dir: &std::path::Path, db: Option<PathBuf>) -> Arc<Engine> {
    Engine::open(EngineConfig {
        db_path: db, db_key: [8; 32],
        api: cl_net::ApiConfig { base_url: url.into(), ws_url: ws.into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "Test phone".into(), media_dir: Some(dir.join("media")),
    }).unwrap()
}

/// A device that is (or, for the new device, will become) a member of `USER`'s account. `registered` = the server knows it as an
/// approved device and it holds a session (an approver); the new device is only provisioned locally so a received history can
/// be applied (the real sign-in persistence is `link_confirm`, covered by link.rs's own flow).
fn dev(fake: &FakeServer, radio: &Arc<Radio>, id: usize, device: &str, registered: bool, caps: NearCaps, ble: BleAdapter, tune: NearTuning) -> Dev {
    dev_db(fake, radio, id, device, registered, caps, ble, tune, false)
}

/// `persist`: the device keeps its database in a file (`<dir>/cl.db`) so a restart can be simulated.
fn dev_db(fake: &FakeServer, radio: &Arc<Radio>, id: usize, device: &str, registered: bool, caps: NearCaps, ble: BleAdapter, tune: NearTuning, persist: bool) -> Dev {
    let dir = tempfile::tempdir().unwrap();
    let e = engine_db(&fake.base_url(), &fake.ws_url(), dir.path(), persist.then(|| dir.path().join("cl.db")));
    e.ensure_identity().unwrap();
    e.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, USER).unwrap(); repo::meta_set(s.conn(), k::DEVICE_ID, device).unwrap(); });
    e.api.set_device_id(Some(device.into()));
    if registered {
        let tok = fake.add_device(USER, device, &e.identity_pub_b64().unwrap(), "Approver phone");
        e.api.set_tokens(Some(cl_net::TokenPair { access: tok, refresh: "r".into() }));
    } else {
        e.api.set_device_id(None);
    }
    let p = TPlatform::new(id, radio.clone(), ble);
    *p.engine.lock().unwrap() = Some(Arc::downgrade(&e));
    let mut cfg = NearConfig::new(caps);
    cfg.tune = tune;
    cfg.finish_sign_in = false;
    cfg.work_dir = Some(dir.path().join("near"));
    e.near_configure(p.clone(), cfg);
    Dev { e, p, dir: Arc::new(dir), device: device.into() }
}

async fn wait(e: &Engine, what: &str, f: impl Fn(&NearState) -> bool) -> NearState {
    let end = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let s = e.near_state();
        if f(&s) { return s; }
        if tokio::time::Instant::now() > end { panic!("timed out waiting for {what}; state = {s:#?}"); }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

fn history(e: &Engine, n: usize, att: Option<usize>) {
    let mut msgs = vec![];
    for i in 0..n {
        let id = format!("m{i}");
        msgs.push(json!({"id": id, "content": {"type": "text", "text": format!("hello {i}"), "client_msg_id": id}, "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": format!("2026-10-{:02}T10:00:00.000Z", 1 + (i % 27))}));
    }
    if let Some(len) = att {
        msgs.push(json!({"id": "ma", "content": {"type": "attachment", "client_msg_id": "ma", "attachment_id": "att-1", "mime": "image/png", "byte_size": len, "file_key_b64": "k", "file_nonce_b64": "n", "filename": "a.png"},
            "sender_device_id": "dev-bob", "sender_user_id": "u-bob", "timestamp": "2026-10-28T10:00:00.000Z"}));
        let dir = e.cfg.media_dir.clone().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let bytes: Vec<u8> = (0..len).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(dir.join("att-1.enc"), bytes).unwrap();
    }
    let vault = json!({ "version": 4, "userId": USER, "deviceId": "d-hist", "topics": [{"conversation_id": "c1", "type": "dm", "title": null, "other_user_id": "u-bob", "created_at": "2026-09-01T00:00:00.000Z"}], "history": {"c1": msgs} });
    let mut s = e.store.lock().unwrap();
    crate::history_vault::import_vault(&mut s, vault.to_string().as_bytes(), USER, "d-hist", NOW).unwrap();
}

fn message_count(e: &Engine) -> i64 { e.with_store(|s| s.conn().query_row("SELECT count(*) FROM messages", [], |r| r.get(0)).unwrap()) }

/// New device N shows a code; approver A scans it. Returns when A shows its sheet.
async fn pair_forward(n: &Dev, a: &Dev) -> NearState {
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "N showing a code", |s| s.phase == Phase::ShowingCode && s.code.as_ref().is_some_and(|c| c.qr_text.is_some())).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Refused || s.phase == Phase::Failed).await
}

/// `pair_forward`, then wait until the approver's sheet would OFFER the history: its local-network probe has passed and the size is known
/// (`available && !estimating`, the exact gate the UI puts on "Approve with history"). Approving earlier is not something a person can do:
/// the approval finishes the relay session, so a probe still under way loses its `lan_offer` ("session gone") and the transfer is
/// silently dropped to approve-only. A test that approves with a transfer must not outrun the probe.
async fn pair_forward_ready(n: &Dev, a: &Dev) -> NearState {
    pair_forward(n, a).await;
    wait(&a.e, "the sheet offering the history", |s| s.offer.as_ref().is_some_and(|o| !o.estimating && o.available)).await
}

async fn approve_and_finish(n: &Dev, a: &Dev, transfer: bool) -> (NearState, NearState) {
    assert!(a.e.near_command(NearCommand::Approve { transfer, include_attachments: true }));
    let ns = wait(&n.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some() || s.phase == Phase::Failed || s.phase == Phase::Refused).await;
    assert_eq!(ns.phase, Phase::Approved, "{ns:#?}");
    assert!(n.e.near_command(NearCommand::ConfirmIdentity));
    let nd = wait(&n.e, "N done", |s| matches!(s.phase, Phase::Done | Phase::Failed | Phase::Refused)).await;
    let ad = wait(&a.e, "A done", |s| matches!(s.phase, Phase::Done | Phase::Failed | Phase::Refused)).await;
    (ad, nd)
}

fn near_off_tune() -> NearTuning { tune() }

// ═══ happy paths ═════════════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bluetooth_only_signs_in_without_a_history() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    assert_eq!(sheet.proven, Some(Prox::Bluetooth));
    assert!(n.e.near_state().code.is_none() || n.e.near_state().phase != Phase::ShowingCode);
    // 11.17: the new device's screen learned which proof succeeded from A's informational status
    let ns = wait(&n.e, "N learns the proof", |s| s.proven == Some(Prox::Bluetooth)).await;
    assert!(matches!(ns.phase, Phase::AwaitingApproval | Phase::ProofVerified), "{ns:#?}");
    assert_eq!(sheet.peer.as_ref().unwrap().label, "Test phone");
    assert!(!sheet.offer.as_ref().unwrap().available, "no local-network path: only Approve is offered");
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert!(nd.done.unwrap().no_history);
    assert_eq!(fake.approvals(), vec!["link_ble".to_string()], "A signed and the server recorded the Bluetooth proof");
    assert!(!a.p.asked_bio.lock().unwrap().is_empty(), "the biometric gate ran before the signature");
    assert!(a.p.radio_clean() && n.p.radio_clean(), "radios stopped");
}

impl TPlatform { fn radio_clean(&self) -> bool { self.radio.adv.lock().unwrap().is_empty() && !self.scanning.load(Ordering::SeqCst) } }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bluetooth_proof_approves_and_transfers_history_with_attachments() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    history(&a.e, 40, Some(10_000));
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    assert_eq!(sheet.proven, Some(Prox::Bluetooth));
    let offer = wait(&a.e, "sized", |s| s.offer.as_ref().is_some_and(|o| !o.estimating)).await.offer.unwrap();
    assert!(offer.messages >= 1 && offer.attachments == 1 && offer.attachment_bytes > 0 && offer.attachment_bytes < offer.total_bytes + 1, "the sheet's counts: {offer:?}");
    // the sheet shows the size before anything is sent, and offers the transfer
    let sheet = wait(&a.e, "estimate", |s| s.offer.as_ref().is_some_and(|o| !o.estimating && o.available)).await;
    let o = sheet.offer.unwrap();
    assert!(o.total_bytes > o.text_bytes && o.text_bytes > 0 && o.record_count > 3, "{o:?}");
    let (ad, nd) = approve_and_finish(&n, &a, true).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    let sum = nd.done.unwrap();
    assert!(!sum.no_history && sum.messages >= 40, "{sum:?}");
    assert_eq!(message_count(&n.e), message_count(&a.e));
    let got = std::fs::read(n.dir.path().join("media/att-1.enc")).expect("attachment cached on the new device");
    assert_eq!(got.len(), 10_000);
    assert_eq!(got, std::fs::read(a.dir.path().join("media/att-1.enc")).unwrap(), "attachment split in 4 KiB parts and reassembled byte for byte");
    assert_eq!(fake.approvals(), vec!["link_ble".to_string()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bluetooth_fails_over_to_the_local_network() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    // Bluetooth is OFF on the approver: the 3 s adapter wait is skipped, the proof is the local network.
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Off, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.proven, Some(Prox::LocalNetwork), "{sheet:#?}");
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    assert_eq!(fake.approvals(), vec!["link_lan".to_string()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bluetooth_that_hears_nothing_falls_through_after_its_cap() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    // Both radios "work" but never hear each other (separate media); 1000x clock: the 12 s scan cap passes in ~12 ms.
    let mut t = tune();
    t.time_accel = 1000;
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, t);
    // N keeps the real clock: a 1000x rotation would change its secret every 30 ms and no scanned code could ever be answered.
    let n = dev(&fake, &Arc::new(Radio::default()), 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.proven, Some(Prox::LocalNetwork), "{sheet:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn neither_bluetooth_nor_network_is_a_refusal_on_both_screens() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Denied, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let ar = wait(&a.e, "A refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(ar.refusal, Some(Refusal::NoProximity));
    assert_eq!(ar.hint, Some(Hint::BluetoothDenied), "the person is told what to do: turn Bluetooth on");
    let nr = wait(&n.e, "N refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(nr.refusal, Some(Refusal::NoProximity));
    assert!(fake.approvals().is_empty(), "nothing was approved and no session was minted");
    assert_eq!(fake.hits("approve"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lan_that_cannot_connect_is_a_refusal_with_a_network_hint() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    // Strict policy and no interfaces: no on-link address exists, as on a phone with Wi-Fi off.
    let mut t = tune();
    t.lan_policy = cl_near::lan::LanPolicy::Strict;
    t.lan_wait = Duration::from_millis(600);
    let a = dev(&fake, &radio, 1, "dev-A", true, desktop(true), BleAdapter::Off, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, t);
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let ar = wait(&a.e, "A refused", |s| s.phase == Phase::Refused).await;
    assert_eq!((ar.refusal, ar.hint), (Some(Refusal::NoProximity), Some(Hint::SameNetwork)));
    wait(&n.e, "N refused", |s| s.phase == Phase::Refused).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_local_network_the_platform_says_is_denied_or_firewalled_is_reported_as_such() {
    for (state, cause) in [(LocalNetwork::Denied, "denied"), (LocalNetwork::Firewall, "firewall"), (LocalNetwork::Unknown, "not_found")] {
        let _g = LOCK.lock().await;
        let fake = FakeServer::start(true, Duration::from_secs(120)).await;
        let radio = Arc::new(Radio::default());
        let mut t = tune();
        t.lan_policy = cl_near::lan::LanPolicy::Strict;
        t.lan_wait = Duration::from_millis(600);
        let a = dev(&fake, &radio, 1, "dev-A", true, desktop(true), BleAdapter::Off, t);
        let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, t);
        a.e.near_set_local_network(state);
        n.e.near_show_code(false).unwrap();
        let st = wait(&n.e, "code", |s| s.code.is_some()).await;
        a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
        let ar = wait(&a.e, "A refused", |s| s.phase == Phase::Refused).await;
        assert_eq!(ar.lan_cause.as_deref(), Some(cause), "the approver's refusal line names what the platform reported: {ar:#?}");
        let nr = wait(&n.e, "N refused", |s| s.phase == Phase::Refused).await;
        assert_eq!(nr.lan_cause.as_deref(), Some(cause), "the new device shows the same line (contract 11.3): {nr:#?}");
    }
}

#[test]
fn an_account_switch_is_its_own_failure_code_not_a_sentence_to_match() {
    let (code, _) = super::sess::failure_code(&SyncError::AccountSwitchRequired);
    assert_eq!(code, "account_switch_required");
    assert_eq!(super::sess::failure_code(&SyncError::State("x".into())).0, "error");
}

// ═══ the other roles ═══════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_approver_shows_a_code_and_the_new_device_scans_it() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    a.e.near_show_invite().unwrap();
    let st = wait(&a.e, "invite", |s| s.phase == Phase::ShowingCode && s.code.is_some()).await;
    let qr = st.code.unwrap().qr_text.unwrap();
    assert!(qr.starts_with("CLN1:"), "screens draw the compact form: {qr}");
    n.e.near_scan_invite(&qr).unwrap();
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Failed).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    assert_eq!(sheet.proven, Some(Prox::Bluetooth));
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert_eq!(fake.approvals(), vec!["link_ble".to_string()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn typed_code_pairs_two_computers_with_no_camera() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, desktop(true), BleAdapter::Unsupported, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Unsupported, tune());
    history(&a.e, 5, None);
    n.e.near_show_code(true).unwrap();
    let st = wait(&n.e, "typed code", |s| s.code.as_ref().is_some_and(|c| c.typed_code.is_some())).await;
    let typed = st.code.unwrap().typed_code.unwrap();
    assert_eq!(typed.len(), 9);
    // lower case and no hyphen are accepted, as people type it
    a.e.near_approve_typed(&typed.replace('-', "").to_lowercase()).unwrap();
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Failed).await;
    assert_eq!(sheet.proven, Some(Prox::LocalNetwork), "{sheet:#?}");
    // F3: two computers with no camera prove only "same network": approve only, whatever the person asks for
    assert!(!sheet.offer.as_ref().unwrap().history_allowed);
    let (ad, nd) = approve_and_finish(&n, &a, true).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert!(nd.done.unwrap().no_history);
    assert_eq!(message_count(&n.e), 0);
    assert_eq!(fake.hits("lookup"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wrong_typed_code_is_refused_and_guessing_is_budgeted() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, desktop(true), BleAdapter::Off, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, tune());
    n.e.near_show_code(true).unwrap();
    wait(&n.e, "typed code", |s| s.code.as_ref().is_some_and(|c| c.typed_code.is_some())).await;
    for i in 0..5 {
        a.e.near_approve_typed("2222-3333").unwrap();
        let s = wait(&a.e, "refusal", |s| s.phase == Phase::Failed).await;
        assert_eq!(s.failure.as_deref(), Some("near_code_unknown"), "attempt {i}: {s:#?}");
    }
    a.e.near_approve_typed("2222-3333").unwrap();
    let s = wait(&a.e, "locked", |s| s.phase == Phase::Failed).await;
    assert_eq!(s.failure.as_deref(), Some("near_locked"), "the sixth guess from this device is refused before the index is read: {s:#?}");
    assert_eq!(fake.hits("scan"), 0, "a miss never reaches scan");
}

// ═══ refusals and edge cases ════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_approver_denies() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    pair_forward(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Deny));
    assert_eq!(wait(&a.e, "A refused", |s| s.phase == Phase::Refused).await.refusal, Some(Refusal::Denied));
    assert_eq!(wait(&n.e, "N refused", |s| s.phase == Phase::Refused).await.refusal, Some(Refusal::Denied));
    assert!(fake.approvals().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failed_biometric_signs_nothing_and_can_be_retried() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    pair_forward(&n, &a).await;
    *a.p.bio.lock().unwrap() = BioOutcome::Failed;
    assert!(a.e.near_command(NearCommand::Approve { transfer: false, include_attachments: false }));
    wait(&a.e, "bio failure noted", |s| s.message.as_deref() == Some("biometric_failed") && !s.biometric_pending).await;
    assert_eq!(fake.hits("approve"), 0, "no signature without the biometric");
    *a.p.bio.lock().unwrap() = BioOutcome::Passed;
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    assert_eq!(fake.hits("approve"), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_scanner_cannot_use_the_session() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let b = dev(&fake, &radio, 3, "dev-B", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval);
    let qr = n.e.near_state().code;
    let qr = qr.and_then(|c| c.qr_text).or_else(|| None);
    // the first scanner holds the pin: the second account device is refused on the relay (403 link_wrong_account)
    if let Some(qr) = qr {
        b.e.near_approve_scan(&qr).unwrap();
        let s = wait(&b.e, "B refused", |s| matches!(s.phase, Phase::Failed | Phase::Refused)).await;
        assert_eq!(s.phase, Phase::Failed, "{s:#?}");
        assert_eq!(s.failure.as_deref(), Some("already_scanning"), "{s:#?}");
        assert!(s.message.as_deref().unwrap().contains("already approving"));
    }
    // and the first one is not disturbed
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn near_disabled_on_the_server_is_reported_so_the_app_can_fall_back() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(false, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let s = wait(&n.e, "failed", |s| s.phase == Phase::Failed).await;
    assert_eq!(s.failure.as_deref(), Some("near_disabled"), "{s:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_expired_code_is_explained_to_the_approver() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_millis(800)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    let qr = st.code.unwrap().qr_text.unwrap();
    tokio::time::sleep(Duration::from_millis(1000)).await;
    a.e.near_approve_scan(&qr).unwrap();
    let s = wait(&a.e, "failed", |s| s.phase == Phase::Failed).await;
    assert!(s.message.as_deref().unwrap_or("").contains("expired"), "{s:#?}");
}

// ═══ rotation, re-opening ═══════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_code_rotates_and_the_previous_one_still_works_but_an_older_one_does_not() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.time_accel = 100; // 30 s rotation = 300 ms
    t.hello_timeout = Duration::from_millis(900);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune_accel(100));
    n.e.near_show_code(false).unwrap();
    let first = wait(&n.e, "code", |s| s.code.is_some()).await.code.unwrap().qr_text.unwrap();
    let second = wait(&n.e, "rotated once", |s| s.code.as_ref().is_some_and(|c| c.qr_text.as_deref() != Some(first.as_str()))).await.code.unwrap().qr_text.unwrap();
    assert_ne!(first, second);
    // same session, new secret
    assert_eq!(&first[..85], &second[..85], "compact form: version, kind, link id and key are the same; only the trailing secret changed");
    // the PREVIOUS secret is still accepted (current + previous)
    a.e.near_approve_scan(&first).unwrap();
    let ok = wait(&a.e, "A moves on", |s| !matches!(s.phase, Phase::Idle | Phase::Scanning | Phase::PeerConnected)).await;
    assert!(matches!(ok.phase, Phase::Negotiating | Phase::ProvingBle | Phase::ProofVerified | Phase::AwaitingApproval), "{ok:#?}");
    a.e.near_cancel();
}

fn tune_accel(x: u32) -> NearTuning { let mut t = tune(); t.time_accel = x; t }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_code_two_rotations_old_is_not_answered() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.hello_timeout = Duration::from_millis(900);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune_accel(200));
    n.e.near_show_code(false).unwrap();
    let first = wait(&n.e, "code", |s| s.code.is_some()).await.code.unwrap().qr_text.unwrap();
    // 150 ms per rotation: wait until the first secret is two rotations behind
    tokio::time::sleep(Duration::from_millis(500)).await;
    a.e.near_approve_scan(&first).unwrap();
    let s = wait(&a.e, "A gives up", |s| s.phase == Phase::Failed).await;
    assert_eq!(s.failure.as_deref(), Some("no_answer"), "a stale screenshot cannot start a sign-in: {s:#?}");
    assert_eq!(fake.hits("approve"), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_nobody_scanned_is_reopened_before_it_expires() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(3)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.reopen_margin = Duration::from_millis(2600); // the server's ttl_s is 3: reopen after 400 ms
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, t);
    n.e.near_show_code(true).unwrap();
    let first = wait(&n.e, "code", |s| s.code.is_some()).await.code.unwrap();
    let second = wait(&n.e, "new session", |s| s.code.as_ref().is_some_and(|c| c.qr_text != first.qr_text)).await.code.unwrap();
    assert_ne!(first.typed_code, second.typed_code, "a re-opened typed session shows a NEW typed code");
    assert!(fake.hits("create") >= 2);
    // the new code works
    a.e.near_approve_scan(second.qr_text.as_deref().unwrap()).unwrap();
    let sheet = wait(&a.e, "sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Failed).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
}

// ═══ relay behaviour ════════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_relay_enforces_its_caps_and_the_client_respects_them() {
    let _g = LOCK.lock().await;
    use cl_near::relay::{RelayTransport, Side};
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    let nn = n.e.link_begin_near(None).await.unwrap();
    let relay = http::HttpRelay::new(n.e.api.clone(), &nn.link_id, false, Duration::from_millis(5)).with_token(nn.relay_token.clone());
    for seq in 1..=32u64 { relay.post(Side::N, seq, vec![seq as u8; 40]).await.unwrap(); }
    let e = relay.post(Side::N, 33, vec![1; 40]).await.unwrap_err();
    assert!(matches!(e, cl_near::NearError::RelayLimit(_)), "the 33rd message is refused (link_relay_full): {e:?}");
    let e = relay.post(Side::N, 40, vec![1; 1537]).await.unwrap_err();
    assert!(matches!(e, cl_near::NearError::Transport(_) | cl_near::NearError::RelayLimit(_)), "a body over 2048 base64 characters is refused: {e:?}");
    let b = relay.fetch(Side::A, 0).await;
    assert!(b.is_err(), "side a needs a bearer token and a scan");
    // seq must increase
    let nn2 = n.e.link_begin_near(None).await.unwrap();
    let r2 = http::HttpRelay::new(n.e.api.clone(), &nn2.link_id, false, Duration::from_millis(5)).with_token(nn2.relay_token.clone());
    r2.post(Side::N, 5, vec![1; 40]).await.unwrap();
    assert!(r2.post(Side::N, 5, vec![1; 40]).await.is_err());
    assert!(r2.post(Side::N, 4, vec![1; 40]).await.is_err());
    r2.post(Side::N, 9, vec![1; 40]).await.unwrap(); // gaps are allowed
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn polling_stays_inside_the_server_buckets_and_survives_a_dropped_request() {
    let _g = LOCK.lock().await;
    use cl_near::relay::{RelayTransport, Side};
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    let nn = n.e.link_begin_near(None).await.unwrap();
    // the production cadence, scaled: 150 ms between GETs here is 1 s there; the check is "never faster than the gap"
    let relay = http::HttpRelay::new(n.e.api.clone(), &nn.link_id, false, Duration::from_millis(150)).with_token(nn.relay_token.clone());
    for _ in 0..8 { relay.fetch(Side::N, 0).await.unwrap(); }
    assert!(fake.max_in_window("relay_get", Duration::from_millis(1000)) <= 7, "at most one GET per gap");
    // a connection dropped by the network is not an expired session
    fake.drop_next(2);
    let b = relay.fetch(Side::N, 0).await.unwrap();
    assert!(b.expires_in_s > 0 && b.messages.is_empty());
    // the production default is one GET a second (a tenth of the 100 / 10 s bucket) and 1.5 s for the session poll (60 / 10 s)
    assert_eq!(NearTuning::default().relay_poll, Duration::from_millis(400));
    assert!(NearTuning::default().session_poll >= Duration::from_millis(1000));
}

// ═══ transfer: drops, resume, kill ═════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_resumes_after_the_connection_drops_mid_way() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    history(&a.e, 30, Some(300_000)); // 74 parts of 4 KiB
    FLAKY.lock().unwrap().replace(120_000); // the first sender connection dies after ~120 KB
    let sheet = pair_forward_ready(&n, &a).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval);
    let (ad, nd) = approve_and_finish(&n, &a, true).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert!(FLAKY.lock().unwrap().is_none(), "the drop really happened");
    assert_eq!(message_count(&n.e), message_count(&a.e));
    assert_eq!(std::fs::read(n.dir.path().join("media/att-1.enc")).unwrap(), std::fs::read(a.dir.path().join("media/att-1.enc")).unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_killed_receiver_can_still_open_and_keep_what_it_holds_and_a_new_session_starts_clean() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev_db(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune(), true);
    history(&a.e, 10, Some(200_000));
    SLOW_LINK.lock().unwrap().replace(Duration::from_millis(15)); // catch it part-way on any host speed (see pause_and_resume)
    pair_forward_ready(&n, &a).await;
    // the receiver is killed after ~60 KB: its engine, tasks and sockets all go away
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    wait(&n.e, "some bytes", |s| s.transfer.is_some_and(|t| !t.sending && t.bytes_done > 40_000)).await;
    n.e.near_cancel();
    a.e.near_cancel();
    // an aborted task finishes the poll it is in (at most one more record), then stops for good: two reads 400 ms apart agree
    tokio::time::sleep(Duration::from_millis(300)).await;
    let held = n.e.near_incoming_progress().expect("progress was persisted on disk");
    assert!(held.records_done > 0 && held.records_done < held.records_total, "{held:?}");
    tokio::time::sleep(Duration::from_millis(400)).await;
    let later = n.e.near_incoming_progress().unwrap();
    assert_eq!(later.records_done, held.records_done, "a cancelled session's receiver is really stopped (not a zombie still writing the spool); held {held:?}");
    let work = n.dir.path().join("near");
    let db = n.dir.path().join("cl.db");
    let keep_dir = n.dir.clone();
    drop(n);
    // the app restarts: a NEW engine over the same private storage and the same database
    let dir2 = tempfile::tempdir().unwrap();
    let e2 = engine_db(&fake.base_url(), &fake.ws_url(), dir2.path(), Some(db));
    e2.ensure_identity().unwrap();
    e2.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, USER).unwrap(); repo::meta_set(s.conn(), k::DEVICE_ID, "dev-N").unwrap(); });
    let p2 = TPlatform::new(7, radio.clone(), BleAdapter::Usable);
    *p2.engine.lock().unwrap() = Some(Arc::downgrade(&e2));
    let mut cfg = NearConfig::new(phone(true, true));
    cfg.tune = tune(); cfg.finish_sign_in = false; cfg.work_dir = Some(work);
    e2.near_configure(p2.clone(), cfg);
    let n2 = Dev { e: e2, p: p2, dir: Arc::new(dir2), device: "dev-N".into() };
    assert!(n2.e.near_incoming_progress().is_some_and(|p| p.records_done >= held.records_done), "the new process sees the interrupted transfer");
    // the transfer key was persisted with the spool, so what arrived opens and can be kept
    let keep = n2.e.near_keep_partial().await.expect("K_xfer survived the restart, so the held records open");
    assert!(keep.messages >= 10, "the message records come first: {keep:?}");
    let left = n2.e.near_incoming_progress();
    assert!(left.is_none(), "keeping wipes the spool; left {left:?}; files {:?}", std::fs::read_dir(keep_dir.path().join("near/incoming")).map(|d| d.flatten().map(|e| e.path()).collect::<Vec<_>>()));
    assert!(n2.e.meta("near_xfer_key").unwrap().is_none(), "...and the key");
    // a new session is a new K_xfer: it starts from zero (the previous frames cannot resume) and completes
    pair_forward_ready(&n2, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    let nd = wait(&n2.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some() || s.phase == Phase::Failed).await;
    assert_eq!(nd.phase, Phase::Approved, "{nd:#?}");
    assert!(n2.e.near_command(NearCommand::ConfirmIdentity));
    let nd = wait(&n2.e, "N done", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    assert_eq!(nd.phase, Phase::Done, "{nd:#?}");
    assert_eq!(message_count(&n2.e), message_count(&a.e));
    assert_eq!(std::fs::read(n2.dir.path().join("media/att-1.enc")).unwrap().len(), 200_000);
    drop(keep_dir);
    assert!(n2.e.near_incoming_progress().is_none(), "the spool is cleared after a successful apply");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keep_what_arrived_applies_the_verified_records_only() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.resume_attempts = 0; // the drop is final: the person chooses to keep what is there
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, t);
    history(&a.e, 20, Some(100_000));
    FLAKY.lock().unwrap().replace(60_000);
    pair_forward_ready(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    let ns = wait(&n.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some()).await;
    assert!(ns.identity.is_some());
    assert!(n.e.near_command(NearCommand::ConfirmIdentity));
    let done = wait(&n.e, "N ended", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    let keep = done.partial.expect("verified records are held, so Keep what arrived is offered");
    assert!(keep.records_done > 0 && keep.records_done < keep.records_total, "{keep:?}");
    let sum = n.e.near_keep_partial().await.unwrap();
    assert!(sum.messages >= 20, "the message records (they come first) were applied: {sum:?}");
    assert!(!n.dir.path().join("media/att-1.enc").exists(), "the incomplete attachment was left out, not half-written");
    assert!(n.e.near_incoming_progress().is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn approve_only_leaves_the_history_alone() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, desktop(true), BleAdapter::Off, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, tune());
    history(&a.e, 10, None);
    pair_forward(&n, &a).await;
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    assert!(nd.done.unwrap().no_history);
    assert_eq!(message_count(&n.e), 0, "nothing was transferred");
}

// ═══ own devices (contract section 7) ═════════════════════════════════════════════════════

/// Two engines wired by an in-memory bus instead of the E2EE self-fan-out (which needs a whole server).
struct Bus { to: Mutex<Option<Arc<Engine>>>, from_user: String, from_device: String }
impl OwnSend for Bus {
    fn send(&self, to_device: &str, mut content: serde_json::Value) {
        content["to"] = to_device.into();
        if let Some(e) = self.to.lock().unwrap().clone() { e.near_on_control(&self.from_user, Some(&self.from_device), &content); }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn own_device_transfer_between_two_signed_in_devices() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let holder = dev(&fake, &radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    let asker = dev(&fake, &radio, 2, "dev-R", true, desktop(true), BleAdapter::Off, tune());
    history(&holder.e, 25, Some(9_000));
    // wire the two engines
    let bus_to_holder = Arc::new(Bus { to: Mutex::new(Some(holder.e.clone())), from_user: USER.into(), from_device: "dev-R".into() });
    let bus_to_asker = Arc::new(Bus { to: Mutex::new(Some(asker.e.clone())), from_user: USER.into(), from_device: "dev-H".into() });
    *asker.e.near.own_send.lock().unwrap() = Some(bus_to_holder);
    *holder.e.near.own_send.lock().unwrap() = Some(bus_to_asker);
    for d in [&holder, &asker] { d.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap()); }
    asker.e.near_own_request("dev-H").unwrap();
    // the holder is asked, and sees who and how big
    let sheet = wait(&holder.e, "holder sheet", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval && s.offer.as_ref().is_some_and(|o| !o.estimating)).await;
    assert!(sheet.offer.unwrap().total_bytes > 0);
    assert_eq!(holder.p.asked_bio.lock().unwrap().len(), 0, "nothing is asked of the biometric before the person acts");
    assert!(holder.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    let done = wait(&asker.e, "asker done", |s| matches!(s.phase, Phase::Done | Phase::Failed | Phase::Refused)).await;
    assert_eq!(done.phase, Phase::Done, "{done:#?}");
    assert_eq!(holder.p.asked_bio.lock().unwrap().len(), 1, "the holder confirmed with a biometric");
    assert_eq!(message_count(&asker.e), message_count(&holder.e));
    assert_eq!(std::fs::read(asker.dir.path().join("media/att-1.enc")).unwrap().len(), 9_000);
    assert_eq!(wait(&holder.e, "holder done", |s| s.phase == Phase::Done).await.phase, Phase::Done);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn own_device_offer_is_declined_and_only_own_fresh_addressed_offers_count() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let holder = dev(&fake, &radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    let asker = dev(&fake, &radio, 2, "dev-R", true, desktop(true), BleAdapter::Off, tune());
    let bus_to_holder = Arc::new(Bus { to: Mutex::new(Some(holder.e.clone())), from_user: USER.into(), from_device: "dev-R".into() });
    let bus_to_asker = Arc::new(Bus { to: Mutex::new(Some(asker.e.clone())), from_user: USER.into(), from_device: "dev-H".into() });
    *asker.e.near.own_send.lock().unwrap() = Some(bus_to_holder);
    *holder.e.near.own_send.lock().unwrap() = Some(bus_to_asker);
    for d in [&holder, &asker] { d.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap()); }
    // hostile or stale offers are ignored: another user, this very device, the wrong target, an old timestamp
    let (ep, nonce) = ([9u8; 32], own::random16());
    let mut good = own::offer_content(&ep, &nonce);
    good["to"] = "dev-H".into();
    holder.e.near_on_control("someone-else", Some("dev-R"), &good);
    holder.e.near_on_control(USER, Some("dev-H"), &good);
    let mut wrong_to = good.clone(); wrong_to["to"] = "dev-X".into();
    holder.e.near_on_control(USER, Some("dev-R"), &wrong_to);
    let mut stale = good.clone(); stale["ts"] = json!(1);
    holder.e.near_on_control(USER, Some("dev-R"), &stale);
    assert_eq!(holder.e.near_state().phase, Phase::Idle, "none of those started anything");
    // a real request, declined
    asker.e.near_own_request("dev-H").unwrap();
    wait(&holder.e, "holder sheet", |s| s.phase == Phase::AwaitingApproval).await;
    assert!(holder.e.near_command(NearCommand::Deny));
    assert_eq!(wait(&asker.e, "asker refused", |s| s.phase == Phase::Refused).await.refusal, Some(Refusal::Denied));
}

/// L3 (security round): an unsolicited offer gets COUNTS only; the export + hashing starts after Approve. The counts are the same ones
/// `near_prepare` would produce, taken without hashing or reading any attachment.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_offer_sheet_counts_without_preparing_and_match_what_prepare_would_say() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let holder = dev(&fake, &radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    history(&holder.e, 25, Some(9_000));
    let part = tune().part_bytes;
    let est = holder.e.near_estimate(part).unwrap();
    let prep = holder.e.near_prepare(part).unwrap();
    assert_eq!((est.messages, est.attachments, est.attachment_bytes, est.total_bytes, est.text_bytes, est.record_count),
               (prep.messages, prep.attachments, prep.attachment_bytes, prep.total_bytes, prep.text_bytes, prep.record_count));
    assert!(est.messages >= 1 && est.attachments == 1 && est.attachment_bytes == 9_000);
}

/// L3: three declines of one device's offers inside ten minutes mute THAT device (no sheet at all); another device still gets its sheet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn three_declines_mute_that_device_and_its_next_offer_shows_no_sheet() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let holder = dev(&fake, &radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    history(&holder.e, 5, None);
    *holder.e.near.own_send.lock().unwrap() = Some(Arc::new(Bus { to: Mutex::new(None), from_user: USER.into(), from_device: "dev-H".into() }));
    holder.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    let offer_from = |dev: &str| {
        let mut o = own::offer_content(&[9u8; 32], &own::random16());
        o["to"] = "dev-H".into();
        holder.e.near_on_control(USER, Some(dev), &o);
    };
    for _ in 0..3 {
        offer_from("dev-R");
        wait(&holder.e, "holder sheet", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval).await;
        assert!(holder.e.near_command(NearCommand::Deny));
        wait(&holder.e, "refused", |s| s.phase == Phase::Refused).await;
    }
    offer_from("dev-R");
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(holder.e.near_state().phase, Phase::Refused, "the muted device's fourth offer opened nothing");
    offer_from("dev-Q");
    wait(&holder.e, "another device's sheet", |s| s.phase == Phase::AwaitingApproval).await;
}

/// B4 (found live): a device that has asked another one for its history and is waiting for the answer must still show the holder sheet when a
/// DIFFERENT device asks it. Before, any active session silently dropped the offer, so a phone that had tapped Transfer never showed a sheet for
/// five minutes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_offer_replaces_this_devices_own_unanswered_request_instead_of_being_dropped() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let me = dev(&fake, &radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    history(&me.e, 5, None);
    *me.e.near.own_send.lock().unwrap() = Some(Arc::new(Bus { to: Mutex::new(None), from_user: USER.into(), from_device: "dev-H".into() }));
    me.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    me.e.near_own_request("dev-X").unwrap();
    wait(&me.e, "own request waiting", |s| s.role == Role::OwnReceiver && s.phase == Phase::AwaitingApproval).await;
    let mut o = own::offer_content(&[9u8; 32], &own::random16());
    o["to"] = "dev-H".into();
    me.e.near_on_control(USER, Some("dev-R"), &o);
    wait(&me.e, "holder sheet over the waiting request", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval).await;
}

/// ... but a sheet that is already up is not replaced by a second device's offer (the first stays; the second is told "not now").
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_offer_does_not_replace_a_sheet_that_is_already_up() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let holder = dev(&fake, &radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    history(&holder.e, 5, None);
    *holder.e.near.own_send.lock().unwrap() = Some(Arc::new(Bus { to: Mutex::new(None), from_user: USER.into(), from_device: "dev-H".into() }));
    holder.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    let offer_from = |dev: &str| { let mut o = own::offer_content(&[9u8; 32], &own::random16()); o["to"] = "dev-H".into(); holder.e.near_on_control(USER, Some(dev), &o); };
    offer_from("dev-R");
    // (wait for the sheet's local count too: its arrival bumps `rev`, which raced the comparison below)
    wait(&holder.e, "first sheet", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval && s.offer.as_ref().is_some_and(|o| !o.estimating)).await;
    let rev = holder.e.near_state().rev;
    offer_from("dev-Q");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let st = holder.e.near_state();
    assert_eq!((st.role, st.phase, st.rev), (Role::OwnSender, Phase::AwaitingApproval, rev), "the first sheet is untouched");
}

// ═══ "the PC said no" (2026-11-25): re-asks, duplicates, busy and older holders ═══════════════════════════

/// Records what a core sends instead of delivering it.
#[derive(Default)]
struct Rec { log: Mutex<Vec<serde_json::Value>> }
impl OwnSend for Rec {
    fn send(&self, to_device: &str, mut content: serde_json::Value) { content["to"] = to_device.into(); self.log.lock().unwrap().push(content); }
}
impl Rec {
    fn of(&self, t: &str) -> Vec<serde_json::Value> { self.log.lock().unwrap().iter().filter(|c| c["type"] == t).cloned().collect() }
}

async fn holder_with_rec(fake: &FakeServer, radio: &Arc<Radio>) -> (Dev, Arc<Rec>) {
    let holder = dev(fake, radio, 1, "dev-H", true, desktop(true), BleAdapter::Off, tune());
    history(&holder.e, 5, None);
    let rec = Arc::new(Rec::default());
    *holder.e.near.own_send.lock().unwrap() = Some(rec.clone());
    holder.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    (holder, rec)
}

/// The owner's report: the asking device gave up on its first request (Back, Cancel, Try again) and asked again with a new nonce; the holder's
/// sheet for the first one was still up, so the holder answered the new one "not now" at once, for the whole life of that sheet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_re_ask_from_the_same_device_replaces_its_undecided_sheet_instead_of_being_told_no() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let (holder, rec) = holder_with_rec(&fake, &radio).await;
    let mut first = own::offer_content(&[9u8; 32], &own::random16());
    first["to"] = "dev-H".into();
    holder.e.near_on_control(USER, Some("dev-R"), &first);
    wait(&holder.e, "first sheet", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval).await;
    let rev = holder.e.near_state().rev;
    let mut second = own::offer_content(&[8u8; 32], &own::random16());
    second["to"] = "dev-H".into();
    holder.e.near_on_control(USER, Some("dev-R"), &second);
    wait(&holder.e, "the sheet now answers the second request", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval && s.rev > rev).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(rec.of("near_answer").is_empty(), "no decline for the re-ask: {:?}", rec.of("near_answer"));
    // the person says not now on the sheet on screen: the answer carries the SECOND nonce, the one the asker waits on, and revision 2
    assert!(holder.e.near_command(NearCommand::Deny));
    wait(&holder.e, "declined", |s| s.phase == Phase::Refused).await;
    let a = rec.of("near_answer");
    assert_eq!(a.len(), 1);
    assert_eq!((a[0]["nonce"].clone(), a[0]["rev"].clone(), a[0].get("busy").cloned()), (second["nonce"].clone(), json!(2), None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_offer_delivered_twice_opens_one_sheet_and_is_never_answered_twice() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let (holder, rec) = holder_with_rec(&fake, &radio).await;
    let mut o = own::offer_content(&[9u8; 32], &own::random16());
    o["to"] = "dev-H".into();
    holder.e.near_on_control(USER, Some("dev-R"), &o);
    wait(&holder.e, "sheet, counted", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval && s.offer.as_ref().is_some_and(|o| !o.estimating)).await;
    let rev = holder.e.near_state().rev;
    holder.e.near_on_control(USER, Some("dev-R"), &o);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(rec.of("near_answer").is_empty(), "a second answer would end the asker's live request");
    assert_eq!(holder.e.near_state().rev, rev, "the sheet is untouched");
    assert!(holder.e.near_command(NearCommand::Deny));
    wait(&holder.e, "declined", |s| s.phase == Phase::Refused).await;
    holder.e.near_on_control(USER, Some("dev-R"), &o);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(holder.e.near_state().phase, Phase::Refused, "a late copy opens no second sheet");
    assert_eq!(rec.of("near_answer").len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn another_devices_offer_while_a_sheet_is_up_is_told_busy_not_not_now() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let (holder, rec) = holder_with_rec(&fake, &radio).await;
    let offer_from = |dev: &str| { let mut o = own::offer_content(&[9u8; 32], &own::random16()); o["to"] = "dev-H".into(); holder.e.near_on_control(USER, Some(dev), &o); o };
    offer_from("dev-R");
    wait(&holder.e, "first sheet", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval).await;
    let q = offer_from("dev-Q");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let a = rec.of("near_answer");
    assert_eq!(a.len(), 1);
    assert_eq!((a[0]["to"].clone(), a[0]["nonce"].clone(), a[0]["declined"].clone(), a[0]["busy"].clone(), a[0]["rev"].clone()), (json!("dev-Q"), q["nonce"].clone(), json!(true), json!(true), json!(2)));
    assert_eq!(holder.e.near_state().phase, Phase::AwaitingApproval);
}

/// The asking side: how a decline reads. `busy` (revision 2) -> Busy; a plain decline from an OLDER holder (no `rev`, e.g. desktop
/// 0.1.4-staging.281) while our earlier, unanswered request to it can still be on its screen -> EarlierRequest; anything else -> Denied.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_asker_tells_busy_and_an_older_holders_earlier_sheet_from_a_persons_no() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let asker = dev(&fake, &radio, 2, "dev-R", true, desktop(true), BleAdapter::Off, tune());
    let rec = Arc::new(Rec::default());
    *asker.e.near.own_send.lock().unwrap() = Some(rec.clone());
    asker.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    // ask and return the nonce of the offer that went out (it leaves from the session task, so wait for it)
    async fn ask(e: &Arc<Engine>, r: &Rec) -> serde_json::Value {
        let before = r.of("near_offer").len();
        e.near_own_request("dev-H").unwrap();
        for _ in 0..500 { if r.of("near_offer").len() > before { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
        let offers = r.of("near_offer");
        assert!(offers.len() > before, "the offer went out");
        offers[offers.len() - 1]["nonce"].clone()
    }
    let decline = |nonce: &serde_json::Value, extra: serde_json::Value| { let mut a = json!({ "type": "near_answer", "v": 1, "nonce": nonce, "declined": true, "to": "dev-R" }); for (k, v) in extra.as_object().unwrap() { a[k] = v.clone(); } a };
    // 1. first request ever, a plain decline (an older holder's person said no): Denied
    let n = ask(&asker.e, &rec).await;
    wait(&asker.e, "waiting", |s| s.role == Role::OwnReceiver && s.phase == Phase::AwaitingApproval).await;
    asker.e.near_on_control(USER, Some("dev-H"), &decline(&n, json!({})));
    let s = wait(&asker.e, "refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(s.refusal.map(|r| r.as_str()), Some("denied"));
    // 2. ask, give up (Back / Cancel / Try again), ask again: the older holder still shows the first sheet and declines the second
    let _abandoned = ask(&asker.e, &rec).await;
    wait(&asker.e, "waiting", |s| s.phase == Phase::AwaitingApproval).await;
    asker.e.near_cancel();
    let n = ask(&asker.e, &rec).await;
    wait(&asker.e, "waiting again", |s| s.phase == Phase::AwaitingApproval).await;
    asker.e.near_on_control(USER, Some("dev-H"), &decline(&n, json!({})));
    let s = wait(&asker.e, "refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(s.refusal.map(|r| r.as_str()), Some("earlier_request"), "not the person's \"not now\"");
    // 3. the same situation with a revision-2 holder: its decline is the person's (it would have replaced the earlier sheet)
    let _abandoned = ask(&asker.e, &rec).await;
    wait(&asker.e, "waiting", |s| s.phase == Phase::AwaitingApproval).await;
    asker.e.near_cancel();
    let n = ask(&asker.e, &rec).await;
    wait(&asker.e, "waiting again", |s| s.phase == Phase::AwaitingApproval).await;
    asker.e.near_on_control(USER, Some("dev-H"), &decline(&n, json!({ "rev": 2 })));
    let s = wait(&asker.e, "refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(s.refusal.map(|r| r.as_str()), Some("denied"));
    // 4. busy (revision 2)
    let n = ask(&asker.e, &rec).await;
    wait(&asker.e, "waiting", |s| s.phase == Phase::AwaitingApproval).await;
    asker.e.near_on_control(USER, Some("dev-H"), &decline(&n, json!({ "busy": true, "rev": 2 })));
    let s = wait(&asker.e, "refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(s.refusal.map(|r| r.as_str()), Some("busy"));
}

#[test]
fn decline_reason_table() {
    use super::Refusal::*;
    // (busy, rev, earlier_pending) -> refusal
    for (busy, rev, earlier, want) in [(true, 2, false, Busy), (true, 2, true, Busy), (true, 1, true, Busy), (false, 1, true, EarlierRequest), (false, 1, false, Denied), (false, 2, true, Denied), (false, 2, false, Denied), (false, 3, true, Denied)] {
        assert_eq!(own::decline_reason(busy, rev, earlier), want, "busy={busy} rev={rev} earlier={earlier}");
    }
    // answers this core sends carry revision 2; a busy one is still a plain decline for an older asker
    let n = own::random16();
    assert_eq!(own::answer_content(&n, None)["rev"], 2);
    assert_eq!(own::answer_content(&n, Some(&[1u8; 32]))["rev"], 2);
    let b = own::answer_busy(&n);
    assert_eq!((b["declined"].clone(), b["busy"].clone()), (json!(true), json!(true)));
}

/// An own-device transfer never uses Bluetooth, so its refusal screen never asks for the Bluetooth permission (found live on Android).
#[test]
fn an_own_device_refusal_does_not_ask_for_bluetooth() {
    use super::{needs_for_role, BleAdapter, LocalNetwork};
    for ble in [BleAdapter::Denied, BleAdapter::DeniedPermanently, BleAdapter::Off, BleAdapter::Unsupported] {
        assert!(needs_for_role(Role::OwnReceiver, ble, LocalNetwork::Granted).is_empty(), "{ble:?}: no Bluetooth need for the receiver of an own-device transfer");
        assert!(needs_for_role(Role::OwnSender, ble, LocalNetwork::Granted).is_empty());
        assert_eq!(needs_for_role(Role::NewDevice, ble, LocalNetwork::Granted).len(), 1, "{ble:?}: the sign-in still asks");
    }
    let n = needs_for_role(Role::OwnReceiver, BleAdapter::Denied, LocalNetwork::Denied);
    assert_eq!(n.iter().map(|x| x.what).collect::<Vec<_>>(), ["local_network"], "the local-network need stays");
}

// ═══ an old client ignores the control messages ═══════════════════════════════════════════

#[test]
fn a_near_control_message_is_not_a_timeline_row_on_this_core() {
    use crate::content::{classify, Effect, KNOWN_TYPES, TIMELINE_TYPES};
    for t in own::NEAR_TYPES {
        assert!(KNOWN_TYPES.contains(&t), "{t} is a known (control) type");
        assert!(!TIMELINE_TYPES.contains(&t));
        assert!(matches!(classify(&json!({ "type": t, "v": 1 })), Effect::Unhandled { .. }), "{t} neither becomes a row nor an `invalid` placeholder");
    }
    // what an OLD core does with the same bytes (the list before this change): an unknown type becomes a visible row
    let old_known = ["text", "attachment", "server_invite", "safety_number", "klipy_gif", "call_event", "system", "pro_gift", "edit", "delete",
        "reaction", "pin", "call_key", "call_key_request", "channel_key", "channel_message", "group_update", "profile_update"];
    assert!(!old_known.contains(&"near_offer"), "documented: an OLD phone core shows 'needs a newer version' for it (see the hand-off)");
}

// ═══ the transfer drop injector ═══════════════════════════════════════════════════════════

/// Test hook read by `xfer::send_with_resume`: kill the first connection after this many bytes.
// ═══ contract 11.1 / 11.7: session lifetimes follow the server ════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_previous_typed_code_still_resolves_after_a_reopen_until_it_expires() {
    let _g = LOCK.lock().await;
    // 12 s sessions, not 5: a typed session now costs two argon2id derivations on each side (lookup hash + secret, ~0.25 s each, several seconds under load)
    let fake = FakeServer::start(true, Duration::from_secs(12)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.reopen_margin = Duration::from_millis(11000); // reopen after 1 s of the server's 12
    t.hello_timeout = Duration::from_secs(6);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, t);
    n.e.near_show_code(true).unwrap();
    let first = wait(&n.e, "code", |s| s.code.as_ref().is_some_and(|c| c.typed_code.is_some())).await.code.unwrap();
    let second = wait(&n.e, "re-opened", |s| s.code.as_ref().is_some_and(|c| c.typed_code != first.typed_code && c.typed_code.is_some())).await.code.unwrap();
    assert_ne!(first.typed_code, second.typed_code);
    // the code read a moment before the re-open is no longer on screen, but its session is still open: it resolves and pairs
    a.e.near_approve_typed(first.typed_code.as_deref().unwrap()).unwrap();
    let sheet = wait(&a.e, "A sheet", |s| matches!(s.phase, Phase::AwaitingApproval | Phase::Failed | Phase::Refused)).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "the previous typed code was answered: {sheet:#?}");
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "N adopted the OLD session end to end: {ad:#?} {nd:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_typed_code_older_than_its_session_does_not_resolve() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(2)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.reopen_margin = Duration::from_millis(1600);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, t);
    n.e.near_show_code(true).unwrap();
    let first = wait(&n.e, "code", |s| s.code.as_ref().is_some_and(|c| c.typed_code.is_some())).await.code.unwrap();
    tokio::time::sleep(Duration::from_millis(2600)).await; // the first session (ttl 2 s) is over
    a.e.near_approve_typed(first.typed_code.as_deref().unwrap()).unwrap();
    let s = wait(&a.e, "A fails", |s| matches!(s.phase, Phase::Failed | Phase::AwaitingApproval)).await;
    assert_eq!(s.phase, Phase::Failed, "{s:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_approval_sheet_lasts_as_long_as_the_server_says_not_a_fixed_120_seconds() {
    let _g = LOCK.lock().await;
    // the session lives 10 s (not 120): the sheet must end with it, long before any fixed client constant
    let fake = FakeServer::start(true, Duration::from_secs(10)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.approval_wait = Duration::from_secs(300);
    t.expiry_margin = Duration::from_millis(500);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, t);
    let t0 = tokio::time::Instant::now();
    pair_forward(&n, &a).await;
    wait(&a.e, "A expires with the session", |s| s.phase == Phase::Expired).await;
    assert!(t0.elapsed() < Duration::from_secs(14), "ended with the server's ttl, took {:?}", t0.elapsed());
    wait(&n.e, "N hears it", |s| s.phase == Phase::Expired).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_extended_session_keeps_the_sheet_open_past_the_original_ttl() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(10)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.approval_wait = Duration::from_secs(300);
    t.expiry_margin = Duration::from_millis(500);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, t);
    let t0 = tokio::time::Instant::now();
    pair_forward(&n, &a).await;
    fake.set_ttl(Duration::from_secs(24)); // the server extended the session (contract 11.7): expires_in_s is authoritative
    tokio::time::sleep(Duration::from_secs(11).saturating_sub(t0.elapsed())).await; // past the original 10 s
    assert_eq!(a.e.near_state().phase, Phase::AwaitingApproval, "{:#?}", a.e.near_state());
    assert_eq!(n.e.near_state().phase, Phase::AwaitingApproval, "{:#?}", n.e.near_state());
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
}

// ═══ contract 11.16 / 11.17: both sides read the relay in every state; status reaches the new device ═══

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_new_device_shows_the_proof_line_and_hears_a_late_abort_at_once() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut ta = tune();
    ta.approval_wait = Duration::from_millis(2500); // the approver's sheet runs out while the new device waits for approval
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, ta);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    let t0 = tokio::time::Instant::now();
    pair_forward(&n, &a).await;
    // the proof line: N saw which proof was being tried, then which one succeeded, then "approve on your other device"
    let ns = wait(&n.e, "N shows the proof and waits", |s| s.phase == Phase::AwaitingApproval && s.proven.is_some()).await;
    assert_eq!(ns.proven, Some(Prox::Bluetooth));
    {
        let l = n.e.near.state_log.lock().unwrap();
        let first_check = l.iter().position(|s| s.checking == Some(Prox::Bluetooth)).expect("N showed 'checking Bluetooth' from A's status");
        let first_proof = l.iter().position(|s| s.proven == Some(Prox::Bluetooth)).expect("N showed the proof");
        assert!(first_check <= first_proof, "the line goes checking -> proven");
        assert!(l.iter().any(|s| s.phase == Phase::AwaitingApproval && s.proven.is_some()), "awaiting_user surfaced");
    }
    // the approver's sheet times out: it sends `abort expired`; N is still waiting and must hear it at once (not at ITS expiry 2 minutes away)
    wait(&a.e, "A expired", |s| s.phase == Phase::Expired).await;
    let t1 = tokio::time::Instant::now();
    let nd = wait(&n.e, "N hears the abort", |s| s.phase == Phase::Expired).await;
    assert_eq!(nd.refusal, Some(Refusal::Expired));
    assert!(t1.elapsed() < Duration::from_secs(2), "the abort reached the waiting device within a poll or two, took {:?}", t1.elapsed());
    assert!(t0.elapsed() < Duration::from_secs(20), "nowhere near the session's own 120 s");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_cancelled_transfer_abort_reaches_the_other_side_in_every_state() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    pair_forward(&n, &a).await;
    // the approver sends no-proximity-style aborts only while proving; here the person simply leaves: the new device keeps waiting
    // (it cannot know), but an explicit deny must reach it through the relay AND the session within a poll
    assert!(a.e.near_command(NearCommand::Deny));
    let t1 = tokio::time::Instant::now();
    wait(&n.e, "N refused", |s| s.phase == Phase::Refused).await;
    assert!(t1.elapsed() < Duration::from_secs(2), "{:?}", t1.elapsed());
}

// ═══ contract 11.15: the transfer is a container sealed under K_xfer ═════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn what_arrives_is_a_container_under_the_session_key_never_plaintext_and_never_a_backup() {
    use cl_crypto::backup_v4::{open_v4_raw, FLAG_RAW_KEY};
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.resume_attempts = 0; // the drop is final, so a partial spool is left to inspect
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, t);
    history(&a.e, 20, Some(100_000));
    FLAKY.lock().unwrap().replace(60_000);
    pair_forward_ready(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    wait(&n.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some()).await;
    assert!(n.e.near_command(NearCommand::ConfirmIdentity));
    let done = wait(&n.e, "N ended", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    assert!(done.partial.is_some(), "{done:#?}");
    let rec = n.dir.path().join("near/incoming/rec");
    let key_hex = n.e.meta("near_xfer_key").unwrap().expect("K_xfer is kept with the resume state, in the device store");
    // 1. the first record is the container header with the raw-key flag
    let head = std::fs::read(rec.join("0.rec")).unwrap()[..112].to_vec();
    assert_eq!((&head[..3], head[3] & FLAG_RAW_KEY), (&[0x43u8, 0x4c, 4][..], 1));
    // 2. nothing on disk carries a plaintext message or the key
    let mut bytes = 0;
    for dir in [rec.clone(), n.dir.path().join("near/incoming")] {
        for e in std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().is_file()) {
            let b = std::fs::read(e.path()).unwrap();
            bytes += b.len();
            assert!(!b.windows(7).any(|w| w == b"hello 0"), "plaintext in {:?}", e.path());
            assert!(!String::from_utf8_lossy(&b).contains(&key_hex), "the key is not stored next to the spool: {:?}", e.path());
        }
    }
    assert!(bytes > 30_000, "records really arrived ({bytes} bytes)");
    // 3. the spooled frames open as a container under that key (header + index + the settings record are held)
    let (state, held) = n.e.near_spool_state().unwrap();
    assert!(state.records.iter().all(|r| r.id.starts_with("part:")), "the transfer unit is a part of the container file");
    let src = super::xfer::SpoolSource::new(&state, rec.clone(), &held).unwrap();
    let key: [u8; 32] = (0..32).map(|i| u8::from_str_radix(&key_hex[2 * i..2 * i + 2], 16).unwrap()).collect::<Vec<_>>().try_into().unwrap();
    let opened = open_v4_raw(&src, &key).unwrap();
    let meta: serde_json::Value = serde_json::from_slice(&opened.read_bytes(&src, "meta").unwrap()).unwrap();
    assert_eq!(meta["userId"], USER);
    assert!(open_v4_raw(&src, &[0u8; 32]).is_err(), "and only under that key");
    // 4. a transfer container is never a backup: a normal restore refuses it cleanly
    let as_file = n.dir.path().join("looks-like-a-backup.enc");
    std::fs::write(&as_file, &head).unwrap();
    assert!(matches!(crate::backup::restore::open_backup(&as_file, "correct horse battery staple"), Err(crate::backup::BackupError::NotABackup)));
    // 5. discard wipes the spool and the key
    n.e.near_incoming_discard();
    assert!(n.e.meta("near_xfer_key").unwrap().is_none());
    assert!(!n.dir.path().join("near/incoming").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stale_spool_and_its_key_expire() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.resume_attempts = 0;
    t.spool_ttl = Duration::from_millis(400);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, t);
    history(&a.e, 10, Some(100_000));
    FLAKY.lock().unwrap().replace(40_000);
    pair_forward_ready(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    wait(&n.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some()).await;
    assert!(n.e.near_command(NearCommand::ConfirmIdentity));
    wait(&n.e, "N ended", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    assert!(n.e.meta("near_xfer_key").unwrap().is_some());
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(n.e.near_incoming_progress().is_none(), "past its lifetime the spool is gone");
    assert!(n.e.meta("near_xfer_key").unwrap().is_none(), "and so is the key");
}

// ═══ contract 11.9: pause and resume ═════════════════════════════════════════════════════

async fn pause_and_resume(by_receiver: bool) {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    history(&a.e, 10, Some(1_500_000));
    // The test must catch the transfer part-way. Loopback moves 1.5 MB in a few ms on an idle host, which is faster than the
    // test can observe progress and pause (it passed only while the box was loaded), so the first connection is a slow link.
    SLOW_LINK.lock().unwrap().replace(Duration::from_millis(15));
    pair_forward_ready(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    wait(&n.e, "some bytes", |s| s.transfer.is_some_and(|t| !t.sending && t.bytes_done > 60_000)).await;
    let (p, q) = if by_receiver { (&n, &a) } else { (&a, &n) };
    assert!(p.e.near_command(NearCommand::Pause));
    let ps = wait(&p.e, "paused by me", |s| s.paused == Some(Paused::Me)).await;
    let qs = wait(&q.e, "told: paused by the peer", |s| s.paused == Some(Paused::Peer)).await;
    assert!(ps.transfer.unwrap().paused && qs.transfer.unwrap().paused);
    assert!(!ps.transfer.unwrap().reconnecting, "a pause is not a dropped connection");
    // persisted on both sides' stores, so the UI can tell paused from interrupted after a restart
    assert!(n.e.near_incoming_progress().unwrap().paused);
    assert!(a.e.meta("near_xfer_paused").unwrap().is_some() && n.e.meta("near_xfer_paused").unwrap().is_some());
    // nothing moves while paused
    let before = n.e.near_state().transfer.unwrap().bytes_done;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(n.e.near_state().transfer.unwrap().bytes_done, before);
    assert!(before < 1_500_000, "paused part-way");
    // resume through the normal want path: both go on, the other side resumes by itself
    assert!(p.e.near_command(NearCommand::Resume));
    wait(&p.e, "resumed", |s| s.paused.is_none()).await;
    wait(&q.e, "resumed too", |s| s.paused.is_none()).await;
    let ns = wait(&n.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some() || s.phase == Phase::Failed).await;
    assert_eq!(ns.phase, Phase::Approved, "{ns:#?}");
    assert!(n.e.near_command(NearCommand::ConfirmIdentity));
    let nd = wait(&n.e, "N done", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    let ad = wait(&a.e, "A done", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert_eq!(std::fs::read(n.dir.path().join("media/att-1.enc")).unwrap(), std::fs::read(a.dir.path().join("media/att-1.enc")).unwrap());
    assert_eq!(message_count(&n.e), message_count(&a.e));
    assert!(n.e.meta("near_xfer_paused").unwrap().is_none() && a.e.meta("near_xfer_paused").unwrap().is_none(), "flags cleared");
    // the approver waited for the acknowledgement: no "reconnecting" once every byte had left (the 2026-11-25 flake; see
    // `after_a_resume_the_approver_waits_for_a_new_device_still_storing_the_backlog`, and CL_NEAR_SLOW_STORE_MS to run this one loaded)
    let l = a.e.near.state_log.lock().unwrap();
    assert!(!l.iter().any(|s| s.transfer.is_some_and(|t| t.reconnecting && t.bytes_total > 0 && t.bytes_done == t.bytes_total)), "no 'reconnecting' after the last byte");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_receiver_pauses_and_resumes_a_transfer() { pause_and_resume(true).await }

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_sender_pauses_and_resumes_a_transfer() { pause_and_resume(false).await }

/// The 2026-11-25 gate flake, made deterministic. After a resume the rest of the history leaves the approver at full speed and piles up in
/// the buffers between the two devices while the new device verifies and stores it record by record (two fsyncs each: seconds on a loaded
/// box or a throttled phone). The approver's wait for the completion acknowledgement used to start at its LAST BYTE and time out on that
/// backlog: it flipped to "reconnecting". If the new device already held the whole tail it finished and applied everything while the
/// approver found nobody to reconnect to and failed with a timeout (the gate); with less in the buffers the two resumed and the flake hid.
/// Either way the "reconnecting" after the last byte is the defect. Now the new device sends progress beacons while it works and the
/// approver waits for them.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn after_a_resume_the_approver_waits_for_a_new_device_still_storing_the_backlog() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.step_timeout = Duration::from_millis(600);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, t);
    history(&a.e, 10, Some(1_500_000));
    SLOW_LINK.lock().unwrap().replace(Duration::from_millis(15));
    pair_forward_ready(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    wait(&n.e, "some bytes", |s| s.transfer.is_some_and(|t| !t.sending && t.bytes_done > 60_000)).await;
    assert!(n.e.near_command(NearCommand::Pause));
    wait(&a.e, "told: paused by the peer", |s| s.paused == Some(Paused::Peer)).await;
    // the resumed connection: the new device is slow to store what arrives, so the approver's tail sits in the buffers for many step timeouts
    SLOW_RECEIVER.lock().unwrap().replace(Duration::from_millis(5));
    let t0 = tokio::time::Instant::now();
    assert!(n.e.near_command(NearCommand::Resume));
    let ns = wait(&n.e, "N confirm", |s| s.phase == Phase::Approved && s.identity.is_some() || s.phase == Phase::Failed).await;
    assert_eq!(ns.phase, Phase::Approved, "{ns:#?}");
    assert!(n.e.near_command(NearCommand::ConfirmIdentity));
    let nd = wait(&n.e, "N done", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    let ad = wait(&a.e, "A done", |s| matches!(s.phase, Phase::Done | Phase::Failed)).await;
    assert!(SLOW_RECEIVER.lock().unwrap().is_none(), "the resumed connection really was the slow one");
    assert!(t0.elapsed() > Duration::from_millis(1800), "the backlog outlasted several step timeouts ({:?})", t0.elapsed());
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert!(nd.done.as_ref().is_some_and(|d| !d.no_history), "the history was applied: {nd:#?}");
    assert_eq!(std::fs::read(n.dir.path().join("media/att-1.enc")).unwrap(), std::fs::read(a.dir.path().join("media/att-1.enc")).unwrap());
    // the approver never mistook the wait for a dropped connection once every byte had left
    let l = a.e.near.state_log.lock().unwrap();
    assert!(!l.iter().any(|s| s.transfer.is_some_and(|t| t.reconnecting && t.bytes_total > 0 && t.bytes_done == t.bytes_total)), "no 'reconnecting' after the last byte");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dropped_connection_is_interrupted_not_paused() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    history(&a.e, 10, Some(300_000));
    FLAKY.lock().unwrap().replace(80_000);
    pair_forward_ready(&n, &a).await;
    let (ad, nd) = approve_and_finish(&n, &a, true).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    let l = a.e.near.state_log.lock().unwrap();
    assert!(l.iter().all(|s| s.paused.is_none()), "a drop never says paused");
    assert!(!n.e.near_incoming_progress().is_some_and(|p| p.paused));
}

pub(crate) static FLAKY: Mutex<Option<u64>> = Mutex::new(None);
/// The first sender connection of the next transfer waits this long after every write (see `ThrottledStream`).
pub(crate) static SLOW_LINK: Mutex<Option<Duration>> = Mutex::new(None);
/// The next receiver connection blocks this long on every chunk and every commit: a new device slow to store what arrives.
pub(crate) static SLOW_RECEIVER: Mutex<Option<Duration>> = Mutex::new(None);
/// `CL_NEAR_SLOW_STORE_MS=<ms>`: EVERY receiver connection stores that slowly (a loaded box: run any transfer test the way the gate does).
pub(crate) fn slow_store_from_env() -> Option<Duration> {
    std::env::var("CL_NEAR_SLOW_STORE_MS").ok()?.parse().ok().map(Duration::from_millis)
}

#[allow(dead_code)]
fn unused(_: PathBuf) { let _ = near_off_tune(); }

// ═══ permissions: the pop-up states, and a fix that resumes the check (owner decision 2026-11-20) ════════════════════════

fn grace(secs: u64) -> NearTuning { let mut t = tune(); t.permission_grace = Duration::from_secs(secs); t }

fn codes(s: &NearState) -> Vec<(&'static str, &'static str, &'static str)> { s.needs.iter().map(|n| (n.what, n.code, n.action)).collect() }

#[test]
fn what_the_platform_reports_maps_to_one_stable_need_each() {
    use BleAdapter as B;
    use LocalNetwork as L;
    let one = |b, l| needs_of(b, l).into_iter().map(|n| (n.what, n.code, n.action)).collect::<Vec<_>>();
    assert_eq!(one(B::Denied, L::Unknown), [("bluetooth", "bluetooth_denied", "ask")]);
    assert_eq!(one(B::DeniedPermanently, L::Unknown), [("bluetooth", "bluetooth_denied_permanently", "open_settings")]);
    assert_eq!(one(B::Off, L::Unknown), [("bluetooth", "bluetooth_off", "turn_on")]);
    assert_eq!(one(B::Unsupported, L::Unknown), [("bluetooth", "bluetooth_unsupported", "none")]);
    assert_eq!(one(B::Usable, L::Denied), [("local_network", "local_network_denied", "ask")]);
    assert_eq!(one(B::Usable, L::DeniedPermanently), [("local_network", "local_network_denied_permanently", "open_settings")]);
    assert_eq!(one(B::Usable, L::Firewall), [("local_network", "local_network_firewall", "none")]);
    // unknown / granted / usable say nothing (the platform answers `Unknown` while its own dialog is up)
    assert!(one(B::Usable, L::Granted).is_empty() && one(B::Unknown, L::Unknown).is_empty());
    // both at once
    assert_eq!(one(B::DeniedPermanently, L::Denied).len(), 2);
    assert_eq!(LocalNetwork::parse("denied_permanently"), L::DeniedPermanently);
    assert_eq!(LocalNetwork::parse("nonsense"), L::Unknown);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn readiness_before_a_session_reads_the_platform_and_follows_a_fix() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let a = dev(&fake, &Arc::new(Radio::default()), 1, "dev-A", true, phone(true, true), BleAdapter::DeniedPermanently, tune());
    a.e.near_set_local_network(LocalNetwork::Denied);
    let r = a.e.near_readiness().unwrap();
    assert_eq!(r.iter().map(|n| n.code).collect::<Vec<_>>(), ["bluetooth_denied_permanently", "local_network_denied"]);
    *a.p.ble.lock().unwrap() = BleAdapter::Usable;
    a.e.near_set_local_network(LocalNetwork::Granted);
    assert!(a.e.near_readiness().unwrap().is_empty(), "after the grant nothing is wrong");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bluetooth_denied_asks_then_a_grant_resumes_the_same_check() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Denied, grace(10));
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    // the check WAITS instead of failing, and says what the person must do
    let w = wait(&a.e, "needs", |s| !s.needs.is_empty()).await;
    assert_eq!(codes(&w), [("bluetooth", "bluetooth_denied", "ask")], "{w:#?}");
    assert_eq!((w.phase, w.hint), (Phase::ProvingBle, Some(Hint::BluetoothDenied)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(a.e.near_state().phase, Phase::ProvingBle, "still waiting: it did not fall through");
    assert_eq!(*a.p.scans_started.lock().unwrap(), 0, "no scan before the grant");
    // the person allows it in the system dialog: no restart, the same session goes on
    *a.p.ble.lock().unwrap() = BleAdapter::Usable;
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Refused || s.phase == Phase::Failed).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    assert_eq!(sheet.proven, Some(Prox::Bluetooth), "the proof is Bluetooth, from the same session");
    assert!(sheet.needs.is_empty() && sheet.hint.is_none(), "the pop-up state cleared itself: {sheet:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn permanently_denied_says_open_settings_and_a_change_in_settings_resumes() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::DeniedPermanently, grace(10));
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let w = wait(&a.e, "needs", |s| !s.needs.is_empty()).await;
    assert_eq!(codes(&w), [("bluetooth", "bluetooth_denied_permanently", "open_settings")]);
    // the person went to Settings and switched it on; the platform tells the core it came back (the poll would notice within 50 ms anyway)
    *a.p.ble.lock().unwrap() = BleAdapter::Usable;
    a.e.near_permissions_changed();
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Refused).await;
    assert_eq!((sheet.phase, sheet.proven), (Phase::AwaitingApproval, Some(Prox::Bluetooth)), "{sheet:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bluetooth_off_waits_and_continue_without_bluetooth_uses_the_local_network() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Off, grace(30));
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let w = wait(&a.e, "needs", |s| !s.needs.is_empty()).await;
    assert_eq!(codes(&w), [("bluetooth", "bluetooth_off", "turn_on")]);
    a.e.near_skip_bluetooth();
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Refused).await;
    assert_eq!((sheet.phase, sheet.proven), (Phase::AwaitingApproval, Some(Prox::LocalNetwork)), "{sheet:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_permission_never_fixed_ends_as_a_refusal_that_keeps_the_pop_up_state() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let mut t = tune();
    t.permission_grace = Duration::from_millis(500);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Off, t);
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let r = wait(&a.e, "refused", |s| s.phase == Phase::Refused).await;
    assert_eq!(r.refusal, Some(Refusal::NoProximity));
    assert_eq!(codes(&r), [("bluetooth", "bluetooth_off", "turn_on")], "the refusal screen can still offer the fix: {r:#?}");
    assert_eq!(r.ble_cause.as_deref(), Some("off"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_network_denied_asks_and_a_grant_resumes_the_check() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(false, true), BleAdapter::Off, grace(10));
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, tune());
    a.e.near_set_local_network(LocalNetwork::DeniedPermanently);
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.is_some()).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let w = wait(&a.e, "needs", |s| !s.needs.is_empty()).await;
    assert_eq!(codes(&w), [("local_network", "local_network_denied_permanently", "open_settings")], "{w:#?}");
    assert_eq!(w.phase, Phase::ProvingLan);
    a.e.near_set_local_network(LocalNetwork::Granted);
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Refused).await;
    assert_eq!((sheet.phase, sheet.proven), (Phase::AwaitingApproval, Some(Prox::LocalNetwork)), "{sheet:#?}");
    assert!(sheet.needs.is_empty(), "{sheet:#?}");
}

// ═══ security round (near-sec) ═══════════════════════════════════════════════════════════════

use cl_near::ble::{self as nble, Advertiser};
use cl_near::code::ProximitySecret;
use cl_near::relay::{Caps, DeviceKind, LanOffer, Message as NMsg, RelayPeer, Who};
use super::http::HttpRelay;

fn b64s(b: &[u8]) -> String { cl_crypto::encoding::b64(b) }

/// F3: a local-network proof is approve only. The sheet says so, the core ignores a request for the history, and nothing is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_local_network_proof_is_approve_only_and_no_history_is_sent() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(false, true), BleAdapter::Off, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, tune());
    history(&a.e, 25, None);
    let sheet = pair_forward(&n, &a).await;
    assert_eq!((sheet.phase, sheet.proven), (Phase::AwaitingApproval, Some(Prox::LocalNetwork)), "{sheet:#?}");
    let o = wait(&a.e, "sized", |s| s.offer.as_ref().is_some_and(|o| !o.estimating)).await.offer.unwrap();
    assert!(!o.history_allowed && !o.available, "the offer says approve only: {o:?}");
    // a hostile or outdated UI asks for the transfer anyway
    let (ad, nd) = approve_and_finish(&n, &a, true).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert!(nd.done.unwrap().no_history, "no history arrived");
    assert_eq!(message_count(&n.e), 0, "and nothing was imported");
    assert!(ad.transfer.is_none(), "the approver never opened a transfer");
    assert_eq!(fake.approvals(), vec!["link_lan".to_string()]);
}

/// F3: after a Bluetooth proof the offer carries `history_allowed`, and the history goes through.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bluetooth_proof_allows_the_history_at_approval() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    history(&a.e, 12, None);
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.proven, Some(Prox::Bluetooth), "{sheet:#?}");
    assert!(sheet.offer.as_ref().unwrap().history_allowed);
    let o = wait(&a.e, "probe + size", |s| s.offer.as_ref().is_some_and(|o| !o.estimating && o.available)).await.offer.unwrap();
    assert!(o.history_allowed && o.available);
    let (ad, nd) = approve_and_finish(&n, &a, true).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert!(!nd.done.unwrap().no_history);
    assert_eq!(message_count(&n.e), message_count(&a.e));
    assert_eq!(fake.approvals(), vec!["link_ble".to_string()]);
}

/// F4: the server substitutes the new device's identity key at scan: the approver ends the handshake with a stable code and signs nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_swapped_identity_key_ends_the_approval_before_anything_is_signed() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, true), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, true), BleAdapter::Usable, tune());
    fake.lie_at_scan(Some(&b64s(&[7u8; 32])), None);
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.as_ref().is_some_and(|c| c.qr_text.is_some())).await;
    a.e.near_approve_scan(st.code.unwrap().qr_text.as_deref().unwrap()).unwrap();
    let s = wait(&a.e, "A ends", |s| matches!(s.phase, Phase::Failed | Phase::Refused | Phase::AwaitingApproval | Phase::Done)).await;
    assert_eq!(s.phase, Phase::Failed, "{s:#?}");
    assert_eq!(s.failure.as_deref(), Some("identity_mismatch"), "a stable code the screens can key on: {s:#?}");
    assert_eq!(fake.hits("approve"), 0, "nothing was signed or sent");
    assert!(fake.approvals().is_empty());
}

/// F5: the server holds only SHA-256 of a token the new device keeps in memory; the QR and the typed code carry no part of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_server_holds_only_the_hash_of_the_relay_token_and_the_qr_never_carries_it() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, tune());
    let nn = n.e.link_begin_near(None).await.unwrap();
    let want = b64s(&<sha2::Sha256 as sha2::Digest>::digest(nn.relay_token.as_ref()));
    assert_eq!(fake.relay_auth_of(&nn.link_id), Some(want), "relay_auth_b64 = standard base64 of SHA-256(token)");
    let secret = ProximitySecret::generate();
    for qr in [cl_near::code::build_near(&nn.link_id, &nn.en_pub, &secret), cl_near::code::build_near_compact(&nn.link_id, &nn.en_pub, &secret).unwrap()] {
        for form in [b64s(nn.relay_token.as_ref()), b64s(nn.relay_token.as_ref()).replace('+', "-").replace('/', "_").trim_end_matches('=').to_owned()] {
            assert!(!qr.contains(&form), "the token is not in the code");
        }
    }
    // two sessions never share a token
    let nn2 = n.e.link_begin_near(None).await.unwrap();
    assert_ne!(nn.relay_token.as_ref(), nn2.relay_token.as_ref());
}

/// F5: without the token nobody can post as `n` (uniform 404), a wrong token is the same, and a far-ahead `seq` is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn only_the_creator_can_post_as_n_and_a_far_ahead_seq_is_refused() {
    use cl_near::relay::{RelayTransport, Side};
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let n = dev(&fake, &radio, 2, "dev-N", false, desktop(true), BleAdapter::Off, tune());
    let nn = n.e.link_begin_near(None).await.unwrap();
    let gap = Duration::from_millis(5);
    let body = vec![7u8; 60];
    let rogue = HttpRelay::new(n.e.api.clone(), &nn.link_id, false, gap);
    let r = rogue.post(Side::N, 1, body.clone()).await;
    assert!(matches!(r, Err(cl_near::NearError::Transport(ref m)) if m == "session gone"), "no token: {r:?}");
    let r = rogue.post(Side::N, 2_147_483_647, body.clone()).await;
    assert!(matches!(r, Err(cl_near::NearError::Transport(ref m)) if m == "session gone"), "no token, huge seq: the jam attempt is a plain 404: {r:?}");
    let wrong = HttpRelay::new(n.e.api.clone(), &nn.link_id, false, gap).with_token(zeroize::Zeroizing::new([9u8; 32]));
    assert!(matches!(wrong.post(Side::N, 1, body.clone()).await, Err(cl_near::NearError::Transport(ref m)) if m == "session gone"), "wrong token");
    assert_eq!(fake.relay_auth_refused(), 3);
    // the creator: seq 1 is fine; a seq far beyond count + 8 is refused even with the token; nothing was burned
    let me = HttpRelay::new(n.e.api.clone(), &nn.link_id, false, gap).with_token(nn.relay_token.clone());
    me.post(Side::N, 1, body.clone()).await.unwrap();
    assert!(me.post(Side::N, 2_147_483_647, body.clone()).await.is_err(), "seq 2^31-1 would kill the session");
    assert!(me.post(Side::N, 11, body.clone()).await.is_err(), "count 1 + 8 = 9 is the last acceptable seq");
    me.post(Side::N, 9, body.clone()).await.unwrap();
    me.post(Side::N, 10, body).await.unwrap();
}

/// F5, end to end: somebody who photographed the QR hammers the relay as `n` while the real pairing runs; the pairing still completes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn somebody_who_saw_the_qr_cannot_jam_the_session() {
    use cl_near::relay::{RelayTransport, Side};
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "code", |s| s.code.as_ref().is_some_and(|c| c.qr_text.is_some())).await;
    let qr = st.code.unwrap().qr_text.unwrap();
    let link = match cl_near::code::parse(&qr).unwrap() { cl_near::code::NearPayload::Near(c) => c.link_id, other => panic!("{other:?}") };
    let rogue = HttpRelay::new(n.e.api.clone(), &link, false, Duration::from_millis(5));
    for seq in [1u64, 2, 2_147_483_647] { assert!(rogue.post(Side::N, seq, vec![1; 40]).await.is_err()); }
    a.e.near_approve_scan(&qr).unwrap();
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || s.phase == Phase::Failed).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    assert_eq!(fake.relay_auth_refused(), 3);
}

/// L2: the biometric prompt names the device by the SEALED label, not by whatever the server said at scan.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_biometric_prompt_uses_the_sealed_label_never_the_servers() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    fake.lie_at_scan(None, Some("Your Bank Security Team"));
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.peer.as_ref().unwrap().label, "Test phone", "the sheet shows the sealed label");
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    let reasons = a.p.asked_reasons.lock().unwrap().clone();
    assert_eq!(reasons.len(), 1, "{reasons:?}");
    assert!(reasons[0].contains("Test phone"), "{reasons:?}");
    assert!(!reasons[0].contains("Bank"), "the server's label never reaches the prompt: {reasons:?}");
}

/// A scripted new device that holds the session's real keys (it created the session) but is NOT the engine: tests drive it by hand to play a
/// hostile or buggy peer against a real approver.
struct Rogue {
    _dev: Dev,
    peer: RelayPeer<HttpRelay>,
    link_id: String,
}

fn rogue_caps() -> Caps { Caps { os: cl_near::relay::Os::Android, kind: DeviceKind::Phone, ble_adv: true, ble_scan: true, lan_listen: true, lan_dial: true } }

/// The approver is a desktop that can scan Bluetooth and dial (so the rogue phone advertises and LISTENS; the approver dials).
fn approver_caps() -> NearCaps { NearCaps { phone: false, os: cl_near::relay::Os::Linux, ble_adv: false, ble_scan: true, lan_listen: true, lan_dial: true, concurrent: false } }

async fn start_rogue(fake: &FakeServer, radio: &Arc<Radio>, a: &Dev) -> Rogue {
    let d = dev(fake, radio, 99, "dev-ROGUE", false, phone(true, true), BleAdapter::Usable, tune());
    let nn = d.e.link_begin_near(None).await.unwrap();
    let secret = ProximitySecret::generate();
    let qr = cl_near::code::build_near_compact(&nn.link_id, &nn.en_pub, &secret).unwrap();
    a.e.near_approve_scan(&qr).unwrap();
    let relay = HttpRelay::new(d.e.api.clone(), &nn.link_id, false, Duration::from_millis(15)).with_token(nn.relay_token.clone());
    let sc = secret.clone();
    let mut peer = RelayPeer::new_device_accept(relay, &nn.link_id, &nn.ek_priv, &nn.identity_pub, move || vec![sc.clone()], Duration::from_secs(10)).await.expect("the approver's hello");
    peer.send(&NMsg::caps_full(&rogue_caps(), &Who { label: "Rogue".into(), platform: "android".into() })).await.unwrap();
    Rogue { _dev: d, peer, link_id: nn.link_id.clone() }
}

impl Rogue {
    /// Advertise a UUID under the real K_ble (the rogue holds K, as any device that scanned the QR does).
    fn advertise(&self, radio: &Radio) -> Advertiser {
        let mut adv = Advertiser::new();
        let keys = self.peer.session().keys().clone();
        let (_r, u) = adv.next_advert(&keys);
        radio.adv.lock().unwrap().push((99, nble::uuid_string(&u)));
        adv
    }
    /// Wait for the approver's `ble_heard`; optionally answer it with the genuine ack.
    async fn hear(&mut self, adv: &Advertiser, ack: bool) -> bool {
        let keys = self.peer.session().keys().clone();
        for _ in 0..200 {
            match self.peer.recv(Duration::from_millis(100)).await {
                Ok(NMsg::BleHeard { mac }) => {
                    let raw = cl_crypto::encoding::from_b64_node(&mac);
                    let mac: [u8; 32] = raw.try_into().unwrap();
                    if ack { if let Some(a) = adv.ack_for_heard(&keys, &mac) { self.peer.send(&NMsg::ble_ack(&a)).await.unwrap(); } }
                    return true;
                }
                Ok(_) | Err(cl_near::NearError::Timeout(_)) => {}
                Err(e) => panic!("{e:?}"),
            }
        }
        false
    }
}

/// L1: a UUID that decrypts under K (the 32-bit tag) but whose advertiser never acks is NOT a proof: the approver gets no sheet.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_heard_uuid_without_the_advertisers_ack_is_not_a_bluetooth_proof() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, approver_caps(), BleAdapter::Usable, tune_accel(20));
    let mut rg = start_rogue(&fake, &radio, &a).await;
    let adv = rg.advertise(&radio);
    assert!(rg.hear(&adv, false).await, "the approver heard the advertisement and answered ble_heard");
    // no ack, and no lan_offer either: the scan cap (12 s / 20 = 0.6 s) runs out, there is no local-network path, the approver refuses
    let s = wait(&a.e, "A decides", |s| matches!(s.phase, Phase::Refused | Phase::AwaitingApproval | Phase::Failed | Phase::Done)).await;
    assert_eq!(s.phase, Phase::Refused, "a heard UUID alone must not open the approval sheet: {s:#?}");
    assert_eq!(s.refusal, Some(Refusal::NoProximity));
    assert_eq!(fake.hits("approve"), 0);
    let _ = rg.link_id;
}

/// L1 + F9: with the genuine ack the proof counts; the approver then dials only the FIRST `lan_offer`, and only once its sheet is on screen.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_approver_does_not_dial_before_its_sheet_and_uses_one_offer_per_session() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, approver_caps(), BleAdapter::Usable, tune());
    let mut rg = start_rogue(&fake, &radio, &a).await;
    // two listeners the rogue will offer, one after the other; each records the approver's phase at the moment a connection arrives
    let phases: Arc<Mutex<Vec<(u8, Phase)>>> = Arc::default();
    let mut ports = vec![];
    for which in 1u8..=2 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        ports.push(l.local_addr().unwrap().port());
        let (ph, e) = (phases.clone(), a.e.clone());
        tokio::spawn(async move { while let Ok((_s, _)) = l.accept().await { ph.lock().unwrap().push((which, e.near_state().phase)); } });
    }
    let adv = rg.advertise(&radio);
    // the offers go out right away, before the approver can possibly have shown its sheet
    for p in &ports { rg.peer.send(&NMsg::lan_offer(&LanOffer { addrs: vec!["127.0.0.1".parse().unwrap()], port: *p, fp: [0u8; 32] })).await.unwrap(); }
    assert!(rg.hear(&adv, true).await);
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval).await;
    assert_eq!(sheet.proven, Some(Prox::Bluetooth), "{sheet:#?}");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let seen = phases.lock().unwrap().clone();
    assert!(!seen.is_empty(), "the approver does dial the first offer once it has shown the sheet");
    assert!(seen.iter().all(|(_, ph)| *ph == Phase::AwaitingApproval), "no connection before the sheet was on screen: {seen:?}");
    assert!(seen.iter().all(|(which, _)| *which == 1), "only the first lan_offer of the session is used: {seen:?}");
    // every failure the approver reports about the local network is the same single reason
    let mut reasons = vec![];
    while let Ok(m) = rg.peer.recv(Duration::from_millis(300)).await { if let NMsg::LanResult { ok, reason, .. } = m { assert!(!ok); reasons.push(reason); } }
    assert!(!reasons.is_empty(), "the approver reported the failed probe");
    assert!(reasons.iter().all(|r| r.as_deref() == Some("not_found")), "one reason toward the peer: {reasons:?}");
}

/// L10: a failure AFTER the claim minted a session revokes that session on the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_failure_after_the_claim_revokes_the_session_it_minted() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    fake.fail_auth_me(true); // the new device cannot learn whose account this is
    pair_forward(&n, &a).await;
    assert!(a.e.near_command(NearCommand::Approve { transfer: false, include_attachments: false }));
    let ns = wait(&n.e, "N fails", |s| matches!(s.phase, Phase::Failed | Phase::Done | Phase::Refused)).await;
    assert_eq!(ns.phase, Phase::Failed, "{ns:#?}");
    let minted = fake.minted_refresh();
    assert_eq!(minted.len(), 1, "the claim minted one session");
    for _ in 0..100 { if fake.revoked().contains(&minted[0]) { break } tokio::time::sleep(Duration::from_millis(50)).await; }
    assert_eq!(fake.revoked(), minted, "and it was revoked (POST /auth/logout with that refresh token)");
}

/// L10: abandoning a claimed sign-in (here: the engine's cancel when finishing is not wanted) also revokes the minted session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn discarding_a_claimed_sign_in_revokes_the_minted_session() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    pair_forward(&n, &a).await;
    let (ad, nd) = approve_and_finish(&n, &a, false).await; // finish_sign_in = false: Confirm discards the minted session
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done));
    let minted = fake.minted_refresh();
    assert_eq!(minted.len(), 1);
    for _ in 0..100 { if fake.revoked().contains(&minted[0]) { break } tokio::time::sleep(Duration::from_millis(50)).await; }
    assert_eq!(fake.revoked(), minted, "a minted session that is not kept is not left alive");
}

/// L4: the debug switch prints relay plaintext, so it exists in debug builds only.
#[test]
fn the_debug_switch_is_compiled_out_of_release_builds() {
    let files = [include_str!("mod.rs"), include_str!("prox.rs"), include_str!("sess.rs"), include_str!("http.rs"), include_str!("own.rs"), include_str!("xfer.rs"), include_str!("fake.rs")];
    let needle = concat!("var_os(\"CL_NEAR", "_DEBUG\")");
    let hits: Vec<&str> = files.iter().flat_map(|f| f.lines()).filter(|l| l.contains(needle)).collect();
    assert_eq!(hits.len(), 1, "exactly one reader of the variable: {hits:?}");
    assert!(hits[0].contains("cfg!(debug_assertions)"), "and it is gated on debug_assertions: {hits:?}");
    #[cfg(not(debug_assertions))]
    { std::env::set_var("CL_NEAR_DEBUG", "1"); assert!(!super::debug_on(), "release build: the variable is ignored"); }
    #[cfg(debug_assertions)]
    { assert_eq!(super::debug_on(), std::env::var_os("CL_NEAR_DEBUG").is_some()); }
}


// ═══ server v14 client list ══════════════════════════════════════════════════════════════════════

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_session_is_bound_to_the_device_at_boot_and_rebound_after_a_device_session_required() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    fake.set_bind_enforce(true);
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    // 1. boot: the near flag is on (`near_configure` ran), so the device registered with its session once.
    wait_until(|| fake.hits("register_device") >= 1).await;
    // 2. the server forgets which session registered the device (restart, a token from before the binding): the next device route answers
    //    `403 device_session_required`, the core re-registers and retries ONCE, and the sign-in goes on.
    fake.unbind_sessions();
    let before = fake.hits("register_device");
    let sheet = pair_forward(&n, &a).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    assert_eq!(fake.device_session_refusals(), 1, "refused exactly once, then it worked");
    assert_eq!(fake.hits("register_device"), before + 1, "one re-registration, not a loop");
    // 3. an explicit bind (the app does this at every boot) answers true and leaves nothing refused afterwards
    fake.unbind_sessions();
    assert!(a.e.near_bind_session().await.unwrap());
    let refusals = fake.device_session_refusals();
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "{ad:#?} {nd:#?}");
    assert_eq!(fake.device_session_refusals(), refusals, "a bound session is never refused");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_the_near_flag_nothing_registers_at_boot_and_nothing_is_retried() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let dir = tempfile::tempdir().unwrap();
    let e = engine(&fake.base_url(), &fake.ws_url(), dir.path());   // never `near_configure`d: flag off
    e.ensure_identity().unwrap();
    e.with_store(|s| { repo::meta_set(s.conn(), k::USER_ID, USER).unwrap(); repo::meta_set(s.conn(), k::DEVICE_ID, "dev-A").unwrap(); });
    e.api.set_device_id(Some("dev-A".into()));
    let tok = fake.add_device(USER, "dev-A", &e.identity_pub_b64().unwrap(), "Approver phone");
    e.api.set_tokens(Some(cl_net::TokenPair { access: tok, refresh: "r".into() }));
    assert!(!e.near_bind_session().await.unwrap(), "flag off: nothing to bind");
    fake.set_bind_enforce(true);
    fake.unbind_sessions();
    let r = e.api.request::<serde_json::Value>(cl_net::reqwest::Method::GET, "/devices/pending", None::<&()>, true).await;
    assert!(r.is_err(), "no retry without the flag");
    assert_eq!(fake.hits("register_device"), 0);
}

async fn wait_until(f: impl Fn() -> bool) {
    let end = tokio::time::Instant::now() + Duration::from_secs(20);
    while !f() { assert!(tokio::time::Instant::now() < end, "timed out"); tokio::time::sleep(Duration::from_millis(15)).await; }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_approver_whose_first_post_is_late_loses_the_pin_and_says_another_device_took_over() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    fake.set_pin_window(Duration::from_millis(300));
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let b = dev(&fake, &radio, 3, "dev-B", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "N showing a code", |s| s.phase == Phase::ShowingCode && s.code.as_ref().is_some_and(|c| c.qr_text.is_some())).await;
    let qr = st.code.unwrap().qr_text.unwrap();
    // A's first relay post is held back (503, retried after a second); B scans once the 300 ms provisional pin has lapsed.
    fake.fail_a_posts(1);
    a.e.near_approve_scan(&qr).unwrap();
    wait_until(|| fake.hits("scan") >= 1).await;
    tokio::time::sleep(Duration::from_millis(450)).await;
    b.e.near_approve_scan(&qr).unwrap();
    let sa = wait(&a.e, "A set aside", |s| matches!(s.phase, Phase::Failed | Phase::Refused)).await;
    assert_eq!((sa.phase, sa.failure.as_deref()), (Phase::Failed, Some("taken_over")), "{sa:#?}");
    // the device that took over carries on
    let sb = wait(&b.e, "B sheet", |s| s.phase == Phase::AwaitingApproval || matches!(s.phase, Phase::Failed | Phase::Refused)).await;
    assert_eq!(sb.phase, Phase::AwaitingApproval, "{sb:#?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scan_that_meets_a_provisional_pin_is_retried_once_after_the_window() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    fake.set_pin_window(Duration::from_millis(500));
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let b = dev(&fake, &radio, 3, "dev-B", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "N showing a code", |s| s.phase == Phase::ShowingCode && s.code.as_ref().is_some_and(|c| c.qr_text.is_some())).await;
    let qr = st.code.unwrap().qr_text.unwrap();
    // A scans (raw: it never posts, so its pin stays provisional). B's first scan is refused (409), B waits `pin_retry` (120 ms: too early?) -- the
    // retry happens once; give it a window it can outlast by making pin_retry longer than the window for this device.
    let link = match cl_near::code::parse(qr.trim()) { Ok(cl_near::code::NearPayload::Near(c)) => c.link_id, _ => panic!("not a near code") };
    super::http::scan(&a.e.api, &link).await.unwrap();
    let mut slow = tune();
    slow.pin_retry = Duration::from_millis(650);
    let b2 = dev(&fake, &radio, 4, "dev-B2", true, phone(true, false), BleAdapter::Usable, slow);
    drop(b);
    b2.e.near_approve_scan(&qr).unwrap();
    let s = wait(&b2.e, "B2 retry note", |s| s.message.as_deref() == Some("scan_retry") || matches!(s.phase, Phase::Failed | Phase::AwaitingApproval)).await;
    assert!(s.message.as_deref() == Some("scan_retry") || s.phase == Phase::AwaitingApproval, "{s:#?}");
    let s = wait(&b2.e, "B2 sheet", |s| s.phase == Phase::AwaitingApproval || matches!(s.phase, Phase::Failed | Phase::Refused)).await;
    assert_eq!(s.phase, Phase::AwaitingApproval, "the retry took the lapsed pin: {s:#?}");
    assert_eq!(s.message, None, "the retry note is gone once the scan went through");
    assert!(fake.hits("scan") >= 3, "A, B2's refused scan and its retry");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_approvers_first_relay_post_commits_the_pin_so_a_rival_cannot_take_it_after_the_window() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    fake.set_pin_window(Duration::from_millis(200));
    let radio = Arc::new(Radio::default());
    let a = dev(&fake, &radio, 1, "dev-A", true, phone(true, false), BleAdapter::Usable, tune());
    let b = dev(&fake, &radio, 3, "dev-B", true, phone(true, false), BleAdapter::Usable, tune());
    let n = dev(&fake, &radio, 2, "dev-N", false, phone(true, false), BleAdapter::Usable, tune());
    n.e.near_show_code(false).unwrap();
    let st = wait(&n.e, "N showing a code", |s| s.phase == Phase::ShowingCode && s.code.as_ref().is_some_and(|c| c.qr_text.is_some())).await;
    let qr = st.code.unwrap().qr_text.unwrap();
    a.e.near_approve_scan(&qr).unwrap();
    let sheet = wait(&a.e, "A sheet", |s| s.phase == Phase::AwaitingApproval || matches!(s.phase, Phase::Failed | Phase::Refused)).await;
    assert_eq!(sheet.phase, Phase::AwaitingApproval, "{sheet:#?}");
    tokio::time::sleep(Duration::from_millis(500)).await;   // well past the provisional window
    b.e.near_approve_scan(&qr).unwrap();
    let s = wait(&b.e, "B refused", |s| matches!(s.phase, Phase::Failed | Phase::Refused)).await;
    assert_eq!(s.failure.as_deref(), Some("already_scanning"), "{s:#?}");
    let (ad, nd) = approve_and_finish(&n, &a, false).await;
    assert_eq!((ad.phase, nd.phase), (Phase::Done, Phase::Done), "A was never disturbed");
}

// ═══ "busy right now" that never cleared (2026-11-26) ══════════════════════════════════════════════════════

/// A holder session that is already past its sheet (the person said Send, the answer went out, the proof is running) belongs to a device
/// that may have died since. When THAT device asks again the old session is replaced; another device is still told busy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_re_ask_from_the_device_of_an_approved_holder_session_replaces_it_instead_of_being_told_busy() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let (holder, rec) = holder_with_rec(&fake, &radio).await;
    let mut first = own::offer_content(&[9u8; 32], &own::random16());
    first["to"] = "dev-H".into();
    holder.e.near_on_control(USER, Some("dev-R"), &first);
    wait(&holder.e, "first sheet", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval).await;
    assert!(holder.e.near_command(NearCommand::Approve { transfer: true, include_attachments: true }));
    // answered: past the sheet, now proving proximity to a peer that never speaks (the asking phone died)
    for _ in 0..500 { if !rec.of("near_answer").is_empty() { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
    assert_eq!(rec.of("near_answer").len(), 1, "the first request was answered");
    let past = holder.e.near_state().phase;
    assert!(!matches!(past, Phase::AwaitingApproval | Phase::Done | Phase::Failed | Phase::Refused | Phase::Expired | Phase::Cancelled | Phase::Idle), "past its sheet: {past:?}");
    // ANOTHER device is told busy
    let mut other = own::offer_content(&[7u8; 32], &own::random16());
    other["to"] = "dev-H".into();
    holder.e.near_on_control(USER, Some("dev-Q"), &other);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let busy: Vec<_> = rec.of("near_answer").into_iter().filter(|a| a["busy"] == true).collect();
    assert_eq!(busy.len(), 1, "dev-Q is told busy: {busy:?}");
    // the SAME device asks again: a new sheet, no decline
    let rev = holder.e.near_state().rev;
    let mut second = own::offer_content(&[8u8; 32], &own::random16());
    second["to"] = "dev-H".into();
    holder.e.near_on_control(USER, Some("dev-R"), &second);
    wait(&holder.e, "a fresh sheet for the re-ask", |s| s.role == Role::OwnSender && s.phase == Phase::AwaitingApproval && s.rev > rev).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rec.of("near_answer").len(), 2, "no further answer (and no busy) for the re-ask: {:?}", rec.of("near_answer"));
}

/// Cancelling (or replacing) an own-device session on THIS device tells the other one, so it does not wait for a peer that is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cancelling_an_own_device_session_tells_the_other_device() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let asker = dev(&fake, &radio, 2, "dev-R", true, desktop(true), BleAdapter::Off, tune());
    let rec = Arc::new(Rec::default());
    *asker.e.near.own_send.lock().unwrap() = Some(rec.clone());
    asker.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    asker.e.near_own_request("dev-H").unwrap();
    for _ in 0..500 { if !rec.of("near_offer").is_empty() { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
    let offer = rec.of("near_offer")[0].clone();
    // the holder answers (a real key pair; only the asker's side of the exchange matters here)
    let (_, ea_pub) = cl_near::keys::generate_keypair();
    let b64url = |b: &[u8]| cl_crypto::encoding::b64_nopad(b).replace('+', "-").replace('/', "_");
    asker.e.near_on_control(USER, Some("dev-H"), &json!({ "type": "near_answer", "v": 1, "nonce": offer["nonce"], "e_pub": b64url(&ea_pub), "rev": 2, "to": "dev-R" }));
    // the session is past the answer and running its proximity proof; then the phone cancels
    wait(&asker.e, "past the answer", |s| s.role == Role::OwnReceiver && s.phase != Phase::AwaitingApproval).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let before = rec.of("near_msg").len();
    let ph = asker.e.near_state().phase;
    assert!(!matches!(ph, Phase::Done | Phase::Failed | Phase::Refused | Phase::Expired | Phase::Cancelled), "still running when cancelled: {ph:?}");
    asker.e.near_cancel();
    for _ in 0..300 { if rec.of("near_msg").len() > before { break; } tokio::time::sleep(Duration::from_millis(10)).await; }
    assert!(rec.of("near_msg").len() > before, "a cancel notice reached the other device");
}

// ═══ xfer-bg: leaving the app (to fetch an authenticator code) while a transfer is being set up ═══════════════

#[test]
fn a_live_own_device_session_wants_the_socket_and_nothing_else_does() {
    use super::own_session_wants_socket as w;
    for p in [Phase::AwaitingApproval, Phase::PeerConnected, Phase::Negotiating, Phase::ProvingLan, Phase::ProofVerified, Phase::Transferring, Phase::TransferPaused] {
        assert!(w(Some(Role::OwnReceiver), p), "asker in {p:?}");
        assert!(w(Some(Role::OwnSender), p), "holder in {p:?}");
    }
    for p in [Phase::Idle, Phase::Done, Phase::Refused, Phase::Expired, Phase::Cancelled, Phase::Failed] {
        assert!(!w(Some(Role::OwnReceiver), p), "ended: {p:?}");
    }
    assert!(!w(None, Phase::AwaitingApproval), "no session task");
    assert!(!w(Some(Role::NewDevice), Phase::AwaitingApproval), "sign-in polls the relay over HTTP; not this rule");
    assert!(!w(Some(Role::Approver), Phase::Transferring));
}

#[test]
fn a_left_behind_request_mark_is_reported_only_while_fresh_and_well_formed() {
    use super::sess::{interrupted_request as ir, OWN_PENDING_REPORT_MS as MAX};
    let now = 2_000_000_000_000i64;
    assert_eq!(ir(Some(&format!("{}|dev-pc", now - 60_000)), now).as_deref(), Some("dev-pc"));
    assert_eq!(ir(Some(&format!("{}|dev-pc", now - MAX + 1)), now).as_deref(), Some("dev-pc"));
    assert_eq!(ir(Some(&format!("{}|dev-pc", now - MAX)), now), None, "too old: the person has moved on");
    assert_eq!(ir(Some(&format!("{}|dev-pc", now + 5_000)), now), None, "from the future (clock change): not trusted");
    assert_eq!(ir(Some(&format!("{now}|")), now), None);
    assert_eq!(ir(Some("garbage"), now), None);
    assert_eq!(ir(Some("x|dev-pc"), now), None);
    assert_eq!(ir(None, now), None);
}

/// The owner's case: the phone asks, the desktop's gate wants the authenticator code, the person leaves the app to read it. The request must keep
/// its socket for the whole wait (the answer and the proof ride it), mark itself as running, and let both go the moment it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_waiting_request_keeps_the_socket_wanted_and_its_mark_until_it_ends() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let me = dev(&fake, &radio, 1, "dev-R", true, phone(false, true), BleAdapter::Off, tune());
    *me.e.near.own_send.lock().unwrap() = Some(Arc::new(Bus { to: Mutex::new(None), from_user: USER.into(), from_device: "dev-R".into() }));
    me.e.with_store(|s| repo::meta_set(s.conn(), "near_self_conv", "self-conv").unwrap());
    assert!(!me.e.near_wants_socket(), "control: nothing running");
    me.e.near_own_request("dev-PC").unwrap();
    wait(&me.e, "own request waiting", |s| s.role == Role::OwnReceiver && s.phase == Phase::AwaitingApproval).await;
    assert!(me.e.near_wants_socket(), "the answer rides the socket");
    let mark = me.e.with_store(|s| repo::meta_get(s.conn(), super::sess::OWN_PENDING_KEY).unwrap());
    assert!(mark.as_deref().is_some_and(|m| m.ends_with("|dev-PC")), "{mark:?}");
    me.e.near_cancel();
    wait(&me.e, "cancelled", |s| !s.phase.is_live()).await;
    assert!(!me.e.near_wants_socket(), "an ended request lets the background grace close the socket again");
    let end = tokio::time::Instant::now() + Duration::from_secs(5);
    while me.e.with_store(|s| repo::meta_get(s.conn(), super::sess::OWN_PENDING_KEY).unwrap()).is_some() {
        assert!(tokio::time::Instant::now() < end, "the mark is cleared when the task ends (abort included)");
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

/// The app died while it waited (Android closed it in the background, the person swiped it away): the next start says so once, instead of
/// coming back to a silent app. Nothing is resumed (no key survives a restart by design).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_the_app_died_in_is_reported_once_on_the_next_start() {
    let _g = LOCK.lock().await;
    let fake = FakeServer::start(true, Duration::from_secs(120)).await;
    let radio = Arc::new(Radio::default());
    let me = dev(&fake, &radio, 1, "dev-R", true, phone(false, true), BleAdapter::Off, tune());
    let fresh = format!("{}|dev-PC", cl_net::api::now_ms() - 90_000);
    me.e.with_store(|s| repo::meta_set(s.conn(), super::sess::OWN_PENDING_KEY, &fresh).unwrap());
    let cfg = || { let mut c = NearConfig::transfer_only(phone(false, true)); c.tune = tune(); c.work_dir = Some(me.dir.path().join("near")); c };
    me.e.near_configure(me.p.clone(), cfg());
    let s = me.e.near_state();
    assert_eq!((s.role, s.phase, s.failure.as_deref()), (Role::OwnReceiver, Phase::Failed, Some("interrupted")), "{s:#?}");
    assert!(s.message.unwrap().contains("closed"));
    assert!(s.peer.is_none(), "the name did not survive the restart: the apps say \"your other device\"");
    assert!(me.e.with_store(|s| repo::meta_get(s.conn(), super::sess::OWN_PENDING_KEY).unwrap()).is_none(), "reported once");
    // a new request can start straight from that end screen
    me.e.near_cancel();
    me.e.near_configure(me.p.clone(), cfg());
    assert_ne!(me.e.near_state().failure.as_deref(), Some("interrupted"), "not twice");
    // a stale mark is dropped silently
    let stale = format!("{}|dev-PC", cl_net::api::now_ms() - super::sess::OWN_PENDING_REPORT_MS - 1);
    me.e.with_store(|s| repo::meta_set(s.conn(), super::sess::OWN_PENDING_KEY, &stale).unwrap());
    me.e.near_configure(me.p.clone(), cfg());
    assert_ne!(me.e.near_state().failure.as_deref(), Some("interrupted"));
    assert!(me.e.with_store(|s| repo::meta_get(s.conn(), super::sess::OWN_PENDING_KEY).unwrap()).is_none());
}
