//! FFI for the closed-beta diagnostics lane (docs/handoff/diagnostics.md). The logic, the wire
//! shapes and every gate live in `cl_sync::beta_diag`; this file only moves plain values across.
//! Nothing here throws: diagnostics must never be able to break the code that reports through it.
use cl_sync::beta_diag as bd;
use serde_json::{Map, Value};

use super::ClEngine;

fn detail_map(json: &str) -> Option<Map<String, Value>> {
    serde_json::from_str::<Value>(json).ok().and_then(|v| match v { Value::Object(m) => Some(m), _ => None })
}

#[derive(uniffi::Record)]
pub struct BetaStateFfi {
    pub server_enabled: bool,
    pub local_enabled: bool,
    pub signed_in: bool,
    /// All three gates open and not paused after refusals: reports are being collected and sent.
    pub active: bool,
    /// Two refusals in a row (an API that does not know this platform): quiet until the next session.
    pub paused: bool,
    pub queued: u32,
}

#[derive(uniffi::Record, Clone, Default)]
pub struct BetaProfileInputFfi {
    pub os_version: String,
    pub build_commit: String,
    pub arch: String,
    pub cpu_model_class: String,
    pub cpu_cores: u32,
    pub ram_gb: f64,
    pub gpu_vendor: String,
    pub gpu_renderer: String,
    pub gpu_accel: bool,
    pub displays: u32,
    pub max_scale_factor: f64,
    pub audio_inputs: u32,
    pub audio_outputs: u32,
    pub camera_count: u32,
    pub network_type: String,
    pub locale: String,
}

#[derive(uniffi::Record, Clone, Default)]
pub struct BetaCallSampleFfi {
    pub rtt_ms: Option<f64>,
    pub loss_pct: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub fps: Option<f64>,
    pub audio_codec: Option<String>,
    pub video_codec_sent: Option<String>,
    pub video_codec_recv: Option<String>,
    pub sent_video: bool,
    pub screen_share: bool,
    pub limitation: Option<String>,
    pub route_protocol: Option<String>,
    pub route_relay: bool,
    /// calls-3: our own camera's outbound numbers + the app's capturer state (see cl_sync::beta_diag::CallSample).
    pub sent_fps: Option<f64>,
    pub sent_frames_encoded: Option<u64>,
    pub sent_width: Option<u32>,
    pub sent_height: Option<u32>,
    pub sent_bytes_delta: Option<u64>,
    pub capturer: Option<String>,
}

#[derive(uniffi::Record, Clone)]
pub struct BetaInboundFfi {
    pub key: String,
    pub unmuted: bool,
    pub packets: u64,
    pub sfu_speaking: bool,
    pub other_packets: Option<u64>,
}

#[derive(uniffi::Record)]
pub struct BetaCallEndFfi {
    /// Show the post-call rating card (every 25th call of 30 s or more, never twice in 10 minutes).
    pub show_card: bool,
    /// The toggle is off: the card's rating is uploaded together with this call's summary (once).
    pub held: bool,
}

/// The server half of the gate (`beta_diagnostics` from the evaluated `/client-status`).
#[uniffi::export]
pub fn beta_set_server_enabled(on: bool) { bd::set_server_enabled(on) }

#[uniffi::export]
pub fn beta_state() -> BetaStateFfi {
    let (g, paused) = bd::gates();
    BetaStateFfi { server_enabled: g.server, local_enabled: g.local, signed_in: g.signed_in, active: g.active() && !paused, paused, queued: bd::queued() }
}

#[uniffi::export]
pub fn beta_is_active() -> bool { bd::is_active() }

/// Report one event. `detail_json` is a JSON object of enums / numbers / bools; anything else in it is dropped.
#[uniffi::export]
pub fn beta_report(kind: String, detail_json: Option<String>, message: Option<String>) -> bool {
    bd::report(&kind, detail_json.as_deref().and_then(detail_map).as_ref(), message.as_deref())
}

#[uniffi::export]
pub fn beta_call_begin(call_type: String, e2ee: bool, now_ms: i64) { bd::call_begin(&call_type, e2ee, now_ms) }
#[uniffi::export]
pub fn beta_call_active() -> bool { bd::call_active() }
#[uniffi::export]
pub fn beta_call_sample(s: BetaCallSampleFfi, now_ms: i64) {
    bd::call_sample(&bd::CallSample {
        rtt_ms: s.rtt_ms, loss_pct: s.loss_pct, jitter_ms: s.jitter_ms, fps: s.fps, audio_codec: s.audio_codec,
        video_codec_sent: s.video_codec_sent, video_codec_recv: s.video_codec_recv, sent_video: s.sent_video, screen_share: s.screen_share,
        limitation: s.limitation, route: s.route_protocol.map(|p| (p, s.route_relay)),
        sent_fps: s.sent_fps, sent_frames_encoded: s.sent_frames_encoded, sent_width: s.sent_width, sent_height: s.sent_height,
        sent_bytes_delta: s.sent_bytes_delta, capturer: s.capturer,
    }, now_ms)
}
/// One call-log entry (`call_join`, `ice_route`, `reconnecting`, `e2ee_decrypt_error`, ...): kept in memory for a
/// manual report, counted in the summary, and a beta event when sharing is on. Detail = JSON object of enums / numbers.
#[uniffi::export]
pub fn beta_call_event(kind: String, detail_json: Option<String>, now_ms: i64) {
    bd::call_event(&kind, detail_json.as_deref().and_then(detail_map).as_ref(), now_ms)
}
#[uniffi::export]
pub fn beta_call_peers(n: u32) { bd::call_peers(n) }
#[uniffi::export]
pub fn beta_call_first_audio(ms: u64) { bd::call_first_audio(ms) }
/// `user` | `remote` | `dropped` | `error` | `kicked` | `shutdown`; the most specific wins.
#[uniffi::export]
pub fn beta_call_end_reason(reason: String) { bd::call_end_reason(&reason) }
/// One-way-audio watch (inbound): true when an unmuted remote mic has been flat for 15 s (fires once per call).
#[uniffi::export]
pub fn beta_call_inbound(readings: Vec<BetaInboundFfi>, now_ms: i64) -> Option<Vec<bool>> {
    let r: Vec<bd::InboundReading> = readings.into_iter().map(|x| bd::InboundReading { key: x.key, unmuted: x.unmuted, packets: x.packets, sfu_speaking: x.sfu_speaking, other_packets: x.other_packets }).collect();
    bd::call_inbound(&r, now_ms).map(|(a, b)| vec![a, b])
}

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Sign-in / boot: this account's toggle becomes the local gate and the signed-in gate opens.
    pub fn beta_start(&self, app_version: String, platform: String) { self.engine.beta_start(&app_version, &platform) }
    /// Sign-out / account switch.
    pub fn beta_stop(&self) { self.engine.beta_stop() }
    pub fn beta_enabled(&self) -> bool { self.engine.beta_enabled() }
    pub fn beta_set_enabled(&self, on: bool) { self.engine.set_beta_enabled(on) }

    /// Queue the device profile (sent once per session; again only when it changed).
    pub fn beta_send_profile(&self, p: BetaProfileInputFfi) {
        let input = bd::ProfileInput {
            os_version: p.os_version, build_commit: p.build_commit, arch: p.arch, cpu_model_class: p.cpu_model_class, cpu_cores: p.cpu_cores, ram_gb: p.ram_gb,
            gpu_vendor: p.gpu_vendor, gpu_renderer: p.gpu_renderer, gpu_accel: p.gpu_accel, displays: p.displays, max_scale_factor: p.max_scale_factor,
            audio_inputs: p.audio_inputs, audio_outputs: p.audio_outputs, camera_count: p.camera_count, network_type: p.network_type, locale: p.locale,
        };
        bd::send_profile(bd::build_profile(&input));
    }

    pub fn beta_call_end(&self, now_ms: i64) -> BetaCallEndFfi {
        let e = self.engine.beta_call_end(now_ms);
        BetaCallEndFfi { show_card: e.show_card, held: e.held }
    }

    /// The person pressed Send on the rating card. Never throws; false = nothing was handed on.
    pub async fn beta_submit_rating(&self, rating: u8, tags: Vec<String>) -> bool {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.beta_submit_rating(rating, tags).await }).await.unwrap_or(false)
    }
    pub fn beta_dismiss_card(&self) { self.engine.beta_dismiss_card() }

    /// Send what is queued. Cheap when idle; call it every minute and after queuing a summary.
    pub async fn beta_flush(&self) {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.beta_flush().await }).await;
    }

    /// Dev builds only: make the next eligible call the 25th.
    pub fn beta_debug_arm_rating(&self) { self.engine.beta_debug_arm_rating() }
}
