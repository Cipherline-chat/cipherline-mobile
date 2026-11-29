//! Closed-beta diagnostics (desktop `utils/betaDiagnostics/*`, API `diagnostics/beta/*`, contract v1).
//!
//! WHAT IT IS. Account-linked, scrubbed failure reports (`events`), one device profile per app
//! session (`profile`) and a per-call quality summary (`call-summary`), uploaded to
//! `POST /v1/diagnostics/beta/{events,profile,call-summary}`. The shapes below are field-for-field
//! desktop's `types.ts`; the server validates them again and drops what does not conform.
//!
//! GATING (desktop `reporter.ts`). Nothing is collected, queued or sent unless ALL of
//!   1. the server said `beta_diagnostics: true` in `GET /v1/client-status`,
//!   2. the person switched "Share beta diagnostics" ON (opt-in, default OFF, per account here),
//!   3. someone is signed in.
//! Any of them going false drops everything queued on the spot. There is NO exception on the phone:
//! with the toggle off the post-call rating card is not offered at all (desktop uploaded the rating
//! with the call summary even then; the phone apps do not, and the API cannot take a rating without
//! its summary: a rating-only body is answered 400 `unknown call_summary_id`). With the toggle on the
//! rating rides the queued summary.
//!
//! PRIVACY. Event `detail` is code-chosen enums and measurements only (`sanitize_detail`: <=12 keys,
//! key `[a-z0-9_]{1,32}`, value number | bool | `[A-Za-z0-9_.:-]{0,64}` that does not look like an id).
//! Free text (`message`) exists only for `unhandled_error`, scrubbed (`diagnostics::scrub_text`) and
//! cut to 300 chars. Peers are a COUNT, call type is dm | group | channel; no id, name, address or
//! message content has a field to live in.
//!
//! VOLUME / OFFLINE. Batches of <=50, flushed every minute or at 20 events; identical events (same
//! kind + fingerprint) inside 10 min are folded into one follow-up with `detail.count`; at most
//! 200 events an hour; the queue lives in memory only (never on disk), bounded to 200.
//!
//! QUIET REFUSAL. A 4xx (the server refused the shape, e.g. a build the server does not yet know the
//! `android` / `ios` platform string for) drops that batch. Two refusals in a row with nothing
//! accepted in between PAUSE the reporter for the rest of the process: no retry storm, no error UI;
//! the next app session tries again.
use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use regex::Regex;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::engine::Engine;

pub const SCHEMA: u32 = 1;

pub const EVENT_KINDS: &[&str] = &[
    // keys / messages
    "key_decrypt_failed", "key_request_unanswered", "key_stale_epoch_refused", "session_reset", "prekeys_low",
    "msg_send_failed", "msg_pending_stuck", "msg_fetch_gap", "history_sync_failed",
    // calls
    "call_join_failed", "call_first_audio_slow", "call_one_way_audio", "call_keyless_wait", "call_e2ee_error",
    "call_reconnect", "call_dropped", "share_failed", "camera_failed", "mic_failed", "call_audio_overload",
    // app
    "app_freeze", "memory_high", "startup_slow", "unhandled_error", "ws_churn", "gpu_fallback", "update_failed", "backup_failed",
];

pub const RATING_TAGS: &[&str] = &["echo", "robotic", "cut_out", "one_way", "lag", "video_frozen", "video_blurry", "share_problem", "too_quiet", "too_loud", "other"];

pub const FLUSH_INTERVAL_MS: i64 = 60_000;
pub const FLUSH_AT: usize = 20;
pub const MAX_BATCH: usize = 50;
pub const DEDUPE_WINDOW_MS: i64 = 10 * 60_000;
pub const HOURLY_CAP: usize = 200;
pub const MAX_QUEUE: usize = 200;
pub const MAX_DETAIL_KEYS: usize = 12;
pub const MAX_MESSAGE: usize = 300;
const HOUR_MS: i64 = 3_600_000;
const MAX_SUMMARIES_KEPT: usize = 5;
/// Two refusals in a row, nothing accepted between: stop for this process.
pub const PAUSE_AFTER_REFUSALS: u32 = 2;

// ── the wire strings this client sends (the server-side allowlists must contain them) ─────────

pub const PLATFORMS: &[&str] = &["android", "ios"];
/// `^\d{1,4}\.\d{1,4}\.\d{1,6}(?:[-+][0-9A-Za-z.-]{1,40})?$`, <= 64 chars (server `APP_VERSION_RE`).
pub fn valid_app_version(v: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    v.len() <= 64 && RE.get_or_init(|| Regex::new(r"^\d{1,4}\.\d{1,4}\.\d{1,6}(?:[-+][0-9A-Za-z.-]{1,40})?$").unwrap()).is_match(v)
}

// ── sanitising ─────────────────────────────────────────────────────────────────────────────────

fn re(cell: &'static OnceLock<Regex>, p: &str) -> &'static Regex { cell.get_or_init(|| Regex::new(p).expect("beta regex")) }

fn is_detail_key(k: &str) -> bool {
    (1..=32).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

fn is_detail_string(v: &str) -> bool {
    v.len() <= 64 && v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-'))
}

/// A string shaped like an identifier (UUID, long hex run, LiveKit SID) rather than an enum.
pub fn looks_like_identifier(v: &str) -> bool {
    static UUID: OnceLock<Regex> = OnceLock::new();
    static HEX: OnceLock<Regex> = OnceLock::new();
    static SID: OnceLock<Regex> = OnceLock::new();
    re(&UUID, r"(?i)[0-9a-f]{8}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{4}-?[0-9a-f]{12}").is_match(v)
        || re(&HEX, r"(?i)[0-9a-f]{20,}").is_match(v)
        || re(&SID, r"^(?:PA|TR|RM|PS|SS|EG|IN|DP|AG|SIP|ST|EP)_[A-Za-z0-9]{6,}$").is_match(v)
}

/// Turn any text into a detail-safe enum string, or `None`.
pub fn enumish(v: &str, max: usize) -> Option<String> {
    let mut s = String::new();
    let mut last_us = true;
    for c in v.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_') { s.push(c); last_us = false; }
        else if !last_us { s.push('_'); last_us = true; }
    }
    let s = s.trim_matches('_').chars().take(max).collect::<String>();
    if s.is_empty() || looks_like_identifier(&s) { None } else { Some(s) }
}

/// The contract's `detail` rules. Anything that does not conform is DROPPED (the key, never the
/// event); numbers are rounded to 2 decimals, non-finite ones dropped. `None` when nothing survives.
pub fn sanitize_detail(detail: &Map<String, Value>) -> Option<Map<String, Value>> {
    let mut out = Map::new();
    for (k, v) in detail {
        if out.len() >= MAX_DETAIL_KEYS { break; }
        if !is_detail_key(k) { continue; }
        match v {
            Value::Number(n) => {
                let Some(f) = n.as_f64().filter(|f| f.is_finite()) else { continue };
                out.insert(k.clone(), if n.is_i64() || n.is_u64() { v.clone() } else { json!((f * 100.0).round() / 100.0) });
            }
            Value::Bool(_) => { out.insert(k.clone(), v.clone()); }
            Value::String(s) => {
                if !is_detail_string(s) || looks_like_identifier(s) { continue; }
                out.insert(k.clone(), v.clone());
            }
            _ => continue,
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Free text for `unhandled_error.message`: the diagnostics scrubber, then <= 300 chars.
pub fn scrub_message(s: &str) -> String { crate::diagnostics::scrub_text(s).chars().take(MAX_MESSAGE).collect() }

/// What the fingerprint is hashed over: kind + the detail's string / bool values (never numbers, so
/// identical failures do not split into buckets).
fn fingerprint_source(kind: &str, detail: &Option<Map<String, Value>>) -> String {
    let mut enums: Vec<String> = detail.iter().flat_map(|d| d.iter()).filter_map(|(k, v)| match v {
        Value::String(s) => Some(format!("{k}={s}")),
        Value::Bool(b) => Some(format!("{k}={b}")),
        _ => None,
    }).collect();
    enums.sort();
    format!("{kind}||{}", enums.join(","))
}

fn sha256_hex(s: &str) -> String { Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect() }

// ── transport result ───────────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Delivered (2xx; the routes also answer 204 while the server switch is off).
    Ok,
    /// 4xx other than 408 / 429: the shape was refused and would be again. Drop it.
    Refused,
    /// Offline, 408, 429, 5xx: keep it for the next tick.
    Retry,
}

pub fn classify(status: Option<u16>) -> Outcome {
    match status {
        Some(s) if (200..300).contains(&s) => Outcome::Ok,
        Some(s) if (400..500).contains(&s) && s != 408 && s != 429 => Outcome::Refused,
        _ => Outcome::Retry,
    }
}

// ── the reporter ───────────────────────────────────────────────────────────────────────────────

struct Pending { kind: String, at_ms: i64, fp_source: String, message: Option<String>, detail: Option<Map<String, Value>> }
struct Window { first_at: i64, kind: String, fp_source: String, detail: Option<Map<String, Value>>, repeats: u64 }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gates { pub server: bool, pub local: bool, pub signed_in: bool }
impl Gates { pub fn active(&self) -> bool { self.server && self.local && self.signed_in } }

/// One request the engine should make: `POST /diagnostics/beta/{route}` with `body`.
#[derive(Clone, Debug)]
pub struct Job { pub route: &'static str, pub body: Value, pub token: u64 }

enum InFlight { Profile, Summary(String), Events(usize) }

pub struct Reporter {
    pub session_id: String,
    app_version: String,
    platform: String,
    gates: Gates,
    paused: bool,
    refusals: u32,
    queue: Vec<Pending>,
    windows: HashMap<String, Window>,
    sent_times: VecDeque<i64>,
    pending_profile: Option<Value>,
    profile_sent: bool,
    last_profile: String,
    pending_summaries: Vec<Value>,
    summaries: Vec<Value>,
    in_flight: Option<(u64, InFlight)>,
    token_seq: u64,
}

impl Reporter {
    pub fn new(session_id: String) -> Self {
        Self {
            session_id, app_version: "0.0.0".into(), platform: "android".into(), gates: Gates::default(), paused: false, refusals: 0,
            queue: vec![], windows: HashMap::new(), sent_times: VecDeque::new(), pending_profile: None, profile_sent: false,
            last_profile: String::new(), pending_summaries: vec![], summaries: vec![], in_flight: None, token_seq: 0,
        }
    }

    pub fn configure(&mut self, app_version: &str, platform: &str) {
        if valid_app_version(app_version) { self.app_version = app_version.to_owned(); }
        if PLATFORMS.contains(&platform) { self.platform = platform.to_owned(); }
    }

    pub fn gates(&self) -> Gates { self.gates }
    pub fn paused(&self) -> bool { self.paused }
    /// All three gates, and not paused after refusals.
    pub fn active(&self) -> bool { self.gates.active() && !self.paused }

    fn set_gates(&mut self, g: Gates) {
        self.gates = g;
        if !g.active() { self.drop_everything(); }
    }
    pub fn set_server(&mut self, on: bool) { self.set_gates(Gates { server: on, ..self.gates }); }
    pub fn set_local(&mut self, on: bool) { self.set_gates(Gates { local: on, ..self.gates }); }
    pub fn set_signed_in(&mut self, on: bool) { self.set_gates(Gates { signed_in: on, ..self.gates }); }

    fn drop_everything(&mut self) {
        self.queue.clear();
        self.windows.clear();
        self.pending_profile = None;
        self.pending_summaries.clear();
        self.summaries.clear();
        self.in_flight = None;
    }

    pub fn queued(&self) -> usize { self.queue.len() + self.pending_summaries.len() + usize::from(self.pending_profile.is_some()) }

    fn under_cap(&mut self, at: i64) -> bool {
        while self.sent_times.front().is_some_and(|t| *t <= at - HOUR_MS) { self.sent_times.pop_front(); }
        self.sent_times.len() < HOURLY_CAP
    }

    fn enqueue(&mut self, p: Pending) {
        if !self.under_cap(p.at_ms) { return; }
        self.sent_times.push_back(p.at_ms);
        self.queue.push(p);
        if self.queue.len() > MAX_QUEUE { let n = self.queue.len() - MAX_QUEUE; self.queue.drain(..n); }
    }

    fn sweep_windows(&mut self, at: i64) {
        let expired: Vec<String> = self.windows.iter().filter(|(_, w)| at - w.first_at >= DEDUPE_WINDOW_MS).map(|(k, _)| k.clone()).collect();
        for k in expired {
            let Some(w) = self.windows.remove(&k) else { continue };
            if w.repeats > 0 {
                let mut d = w.detail.clone().unwrap_or_default();
                d.insert("count".into(), json!(w.repeats));
                self.enqueue(Pending { kind: w.kind, at_ms: at, fp_source: w.fp_source, message: None, detail: Some(d) });
            }
        }
    }

    /// Queue one event. Does nothing unless active. `message` only travels with `unhandled_error`.
    /// Returns true when the queue is now big enough that the caller should flush.
    pub fn report(&mut self, kind: &str, detail: Option<&Map<String, Value>>, message: Option<&str>, now: i64) -> bool {
        if !self.active() || !EVENT_KINDS.contains(&kind) { return false; }
        self.sweep_windows(now);
        // One key slot is kept for the follow-up's `count`.
        let detail = detail.and_then(sanitize_detail).map(|d| if d.len() > MAX_DETAIL_KEYS - 1 { d.into_iter().take(MAX_DETAIL_KEYS - 1).collect() } else { d });
        let message = if kind == "unhandled_error" { message.map(scrub_message).filter(|m| !m.is_empty()) } else { None };
        let fp_source = fingerprint_source(kind, &detail);
        if let Some(w) = self.windows.get_mut(&fp_source) {
            if now - w.first_at < DEDUPE_WINDOW_MS {
                w.repeats += detail.as_ref().and_then(|d| d.get("count")).and_then(Value::as_u64).unwrap_or(1);
                return false;
            }
        }
        self.windows.insert(fp_source.clone(), Window { first_at: now, kind: kind.to_owned(), fp_source: fp_source.clone(), detail: detail.clone(), repeats: 0 });
        self.enqueue(Pending { kind: kind.to_owned(), at_ms: now, fp_source, message, detail });
        self.queue.len() >= FLUSH_AT
    }

    fn envelope(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("schema".into(), json!(SCHEMA));
        m.insert("session_id".into(), json!(self.session_id));
        m.insert("app_version".into(), json!(self.app_version));
        m.insert("platform".into(), json!(self.platform));
        m
    }

    /// Queue the device profile (`core`: the profile fields without the envelope). Sent once per
    /// session; again only when it changed.
    pub fn send_profile(&mut self, core: Map<String, Value>) {
        if !self.active() { return; }
        let mut body = self.envelope();
        for (k, v) in core { body.insert(k, v); }
        let body = Value::Object(body);
        if self.profile_sent && self.last_profile == body.to_string() { return; }
        self.pending_profile = Some(body);
    }

    /// Queue a call summary (call end). Returns its id for a later rating; `None` when inactive.
    pub fn send_call_summary(&mut self, core: Map<String, Value>) -> Option<String> {
        if !self.active() { return None; }
        let id = cl_crypto::channel::random_uuid();
        let mut body = self.envelope();
        body.insert("call_summary_id".into(), json!(id));
        for (k, v) in core { body.insert(k, v); }
        let body = Value::Object(body);
        self.summaries.push(body.clone());
        if self.summaries.len() > MAX_SUMMARIES_KEPT { self.summaries.remove(0); }
        self.pending_summaries.push(body);
        Some(id)
    }

    /// The 1-tap rating under the same `call_summary_id`. If the summary has not gone out yet the
    /// rating rides inside it; otherwise a rating-only body is queued (the server attaches it and never
    /// overwrites metrics).
    pub fn rate_call(&mut self, id: &str, rating: u8, tags: &[String]) -> bool {
        if !self.active() || !(1..=5).contains(&rating) { return false; }
        let Some(s) = self.summaries.iter().find(|s| s["call_summary_id"] == id).cloned() else { return false };
        let tags = clean_tags(tags);
        // A summary already on the wire cannot take the rating any more: it goes alone.
        let on_the_wire = matches!(&self.in_flight, Some((_, InFlight::Summary(x))) if x == id);
        let riding = if on_the_wire { None } else { self.pending_summaries.iter_mut().find(|p| p["call_summary_id"] == id && p.get("call_type").is_some()) };
        if let Some(p) = riding {
            p["rating"] = json!(rating);
            if !tags.is_empty() { p["rating_tags"] = json!(tags); }
        } else {
            self.pending_summaries.retain(|p| p["call_summary_id"] != id || p.get("call_type").is_some());
            let mut body = Map::new();
            body.insert("schema".into(), json!(SCHEMA));
            body.insert("call_summary_id".into(), json!(id));
            for k in ["session_id", "app_version", "platform"] { body.insert(k.into(), s[k].clone()); }
            body.insert("rating".into(), json!(rating));
            if !tags.is_empty() { body.insert("rating_tags".into(), json!(tags)); }
            self.pending_summaries.push(Value::Object(body));
        }
        true
    }

    /// The next request to make, or `None` (nothing queued / inactive / one already out).
    pub fn next_job(&mut self, now: i64) -> Option<Job> {
        if !self.active() || self.in_flight.is_some() { return None; }
        self.sweep_windows(now);
        self.token_seq += 1;
        let token = self.token_seq;
        if let Some(p) = self.pending_profile.clone() {
            self.in_flight = Some((token, InFlight::Profile));
            return Some(Job { route: "profile", body: p, token });
        }
        if let Some(s) = self.pending_summaries.first().cloned() {
            let id = s["call_summary_id"].as_str().unwrap_or_default().to_owned();
            self.in_flight = Some((token, InFlight::Summary(id)));
            return Some(Job { route: "call-summary", body: s, token });
        }
        if self.queue.is_empty() { return None; }
        let n = self.queue.len().min(MAX_BATCH);
        let events: Vec<Value> = self.queue[..n].iter().map(|p| {
            let mut e = Map::new();
            e.insert("kind".into(), json!(p.kind));
            e.insert("at".into(), json!(cl_crypto::time::to_iso(p.at_ms)));
            e.insert("fingerprint".into(), json!(sha256_hex(&p.fp_source)));
            if let Some(m) = &p.message { e.insert("message".into(), json!(m)); }
            if let Some(d) = &p.detail { e.insert("detail".into(), Value::Object(d.clone())); }
            Value::Object(e)
        }).collect();
        let mut body = self.envelope();
        body.insert("events".into(), Value::Array(events));
        self.in_flight = Some((token, InFlight::Events(n)));
        Some(Job { route: "events", body: Value::Object(body), token })
    }

    /// Record what happened to a job. Returns whether more may be sent right now.
    pub fn complete(&mut self, token: u64, outcome: Outcome) -> bool {
        let Some((t, what)) = self.in_flight.take() else { return false };
        if t != token { return false; }
        match outcome {
            Outcome::Retry => return false,
            Outcome::Ok => self.refusals = 0,
            Outcome::Refused => {
                self.refusals += 1;
                if self.refusals >= PAUSE_AFTER_REFUSALS { self.paused = true; self.drop_everything(); return false; }
            }
        }
        match what {
            InFlight::Profile => {
                if let Some(b) = self.pending_profile.take() { if outcome == Outcome::Ok { self.profile_sent = true; self.last_profile = b.to_string(); } }
            }
            InFlight::Summary(id) => { if let Some(i) = self.pending_summaries.iter().position(|p| p["call_summary_id"] == id.as_str()) { self.pending_summaries.remove(i); } }
            InFlight::Events(n) => { let n = n.min(self.queue.len()); self.queue.drain(..n); }
        }
        true
    }
}

fn clean_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for t in tags { if RATING_TAGS.contains(&t.as_str()) && !out.contains(t) { out.push(t.clone()); } }
    out
}

// ── the call summary ───────────────────────────────────────────────────────────────────────────

pub const DURATION_BUCKETS: [u32; 8] = [0, 30, 60, 300, 900, 1800, 3600, 7200];
const MAX_SAMPLES: usize = 5000;
/// A gap longer than this between two samples (suspend, a frozen UI) is not "limited" time.
const MAX_SAMPLE_GAP_MS: i64 = 10_000;

pub fn duration_bucket(seconds: f64) -> u32 { DURATION_BUCKETS.iter().copied().filter(|b| seconds >= f64::from(*b)).last().unwrap_or(0) }

/// Nearest-rank percentile, one decimal; 0 for an empty list.
pub fn percentile(values: &[f64], p: f64) -> f64 {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() { return 0.0; }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = (((p / 100.0) * v.len() as f64).ceil() as usize).saturating_sub(1).min(v.len() - 1);
    (v[rank] * 10.0).round() / 10.0
}

/// ICE route (`udp` / `tcp` / `tls` + whether the chosen candidate is a relay) → the contract's transport.
pub fn transport_from_route(protocol: &str, relay: bool) -> &'static str {
    let p = protocol.to_ascii_lowercase();
    if relay {
        return match p.as_str() { "udp" | "turn-udp" => "turn_udp", "tcp" | "tls" | "turn-tcp" | "turn-tls" => "turn_tcp", _ => "unknown" };
    }
    match p.as_str() { "udp" => "udp", "tcp" => "tcp", _ => "unknown" }
}

fn codec_name(c: &str) -> Option<String> {
    let c = c.to_ascii_lowercase();
    (!c.is_empty() && c.len() <= 24 && c.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))).then_some(c)
}

fn most_common(m: &HashMap<String, u32>) -> Option<String> {
    m.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| b.0.cmp(a.0))).map(|(k, _)| k.clone())
}

/// One stats reading (every field optional: a phone often has no video).
#[derive(Clone, Debug, Default)]
pub struct CallSample {
    pub rtt_ms: Option<f64>,
    /// Packet loss over the interval since the previous sample, percent.
    pub loss_pct: Option<f64>,
    pub jitter_ms: Option<f64>,
    /// Frames per second of what we RECEIVE as video.
    pub fps: Option<f64>,
    pub audio_codec: Option<String>,
    pub video_codec_sent: Option<String>,
    pub video_codec_recv: Option<String>,
    pub sent_video: bool,
    pub screen_share: bool,
    /// `cpu` | `bandwidth` | `other` | `none` (outbound `qualityLimitationReason`).
    pub limitation: Option<String>,
    /// ICE route of the chosen pair: protocol + whether it is a relay.
    pub route: Option<(String, bool)>,
    /// calls-3: what our own camera really SENDS — a published camera with 0 fps / no new frames is a dead capturer, which a
    /// report could not show before (only the codec was there). Outbound `framesPerSecond`, `framesEncoded`, frame size, and the
    /// bytes sent since the previous sample.
    pub sent_fps: Option<f64>,
    pub sent_frames_encoded: Option<u64>,
    pub sent_width: Option<u32>,
    pub sent_height: Option<u32>,
    pub sent_bytes_delta: Option<u64>,
    /// The app's view of its capturer: `capturing` | `no_frames` | `paused` | `restarting` | `failed` (fixed words only).
    pub capturer: Option<String>,
}

/// The report row for our own camera (`webrtc.samples[].outbound[]`). Pure, unit-tested.
pub fn outbound_camera_row(s: &CallSample) -> Value {
    let mut row = json!({ "kind": "video", "track": "self-camera", "codec": s.video_codec_sent, "quality_limitation_reason": s.limitation });
    if let Some(v) = s.sent_fps { row["fps"] = json!((v * 10.0).round() / 10.0); }
    if let Some(v) = s.sent_frames_encoded { row["frames_encoded"] = json!(v); }
    if let Some(v) = s.sent_width { row["frame_width"] = json!(v); }
    if let Some(v) = s.sent_height { row["frame_height"] = json!(v); }
    if let Some(v) = s.sent_bytes_delta { row["bytes_sent_delta"] = json!(v); }
    if let Some(c) = s.capturer.as_deref().filter(|c| ["capturing", "no_frames", "paused", "restarting", "failed"].contains(c)) { row["capturer"] = json!(c); }
    row
}

pub struct CallAccumulator {
    call_type: String,
    e2ee: bool,
    started_at: i64,
    rtt: Vec<f64>, loss: Vec<f64>, jitter: Vec<f64>, fps: Vec<f64>,
    audio_codecs: HashMap<String, u32>, sent_codecs: HashMap<String, u32>, recv_codecs: HashMap<String, u32>,
    sent_video: bool, screen_share: bool,
    cpu_limited_ms: i64, bw_limited_ms: i64,
    last_sample_at: Option<i64>,
    transport: &'static str,
    freezes: u32, reconnects: u32, e2ee_errors: u32, peers_max: u32,
    first_audio_ms: Option<u64>,
    end_reason: Option<&'static str>,
}

fn end_rank(r: &str) -> u8 { match r { "error" => 6, "kicked" => 5, "dropped" => 4, "shutdown" => 3, "remote" => 2, _ => 1 } }
fn end_reason_static(r: &str) -> Option<&'static str> { ["user", "remote", "dropped", "error", "kicked", "shutdown"].into_iter().find(|x| *x == r) }

impl CallAccumulator {
    pub fn new(call_type: &str, e2ee: bool, started_at: i64) -> Self {
        let call_type = if ["dm", "group", "channel"].contains(&call_type) { call_type } else { "dm" }.to_owned();
        Self {
            call_type, e2ee, started_at, rtt: vec![], loss: vec![], jitter: vec![], fps: vec![], audio_codecs: HashMap::new(), sent_codecs: HashMap::new(),
            recv_codecs: HashMap::new(), sent_video: false, screen_share: false, cpu_limited_ms: 0, bw_limited_ms: 0, last_sample_at: None, transport: "unknown",
            freezes: 0, reconnects: 0, e2ee_errors: 0, peers_max: 0, first_audio_ms: None, end_reason: None,
        }
    }

    pub fn on_sample(&mut self, s: &CallSample, at: i64) {
        if self.rtt.len() + self.loss.len() > MAX_SAMPLES * 2 { return; }
        if let Some(v) = s.rtt_ms { self.rtt.push(v); }
        if let Some(v) = s.loss_pct { self.loss.push(v.clamp(0.0, 100.0)); }
        if let Some(v) = s.jitter_ms { self.jitter.push(v); }
        if let Some(v) = s.fps { self.fps.push(v); }
        for (c, m) in [(&s.audio_codec, &mut self.audio_codecs), (&s.video_codec_sent, &mut self.sent_codecs), (&s.video_codec_recv, &mut self.recv_codecs)] {
            if let Some(c) = c.as_deref().and_then(codec_name) { *m.entry(c).or_default() += 1; }
        }
        self.sent_video |= s.sent_video;
        self.screen_share |= s.screen_share;
        if let Some((p, relay)) = &s.route { self.transport = transport_from_route(p, *relay); }
        if let Some(last) = self.last_sample_at {
            let dt = at - last;
            if dt > 0 && dt <= MAX_SAMPLE_GAP_MS {
                match s.limitation.as_deref() { Some("cpu") => self.cpu_limited_ms += dt, Some("bandwidth") => self.bw_limited_ms += dt, _ => {} }
            }
        }
        self.last_sample_at = Some(at);
    }

    /// A call-event counter (`reconnecting`, `freeze_start`, `e2ee_decrypt_error`).
    pub fn on_event(&mut self, kind: &str) {
        match kind { "freeze_start" => self.freezes += 1, "reconnecting" => self.reconnects += 1, "e2ee_decrypt_error" => self.e2ee_errors += 1, _ => {} }
    }

    /// Whether any network measurement was taken. A summary with nothing measured in it would report
    /// zeros as if they were readings, so it is neither sent nor offered a rating.
    pub fn has_metrics(&self) -> bool { !self.rtt.is_empty() || !self.loss.is_empty() || !self.jitter.is_empty() }

    pub fn note_peers(&mut self, n: u32) { self.peers_max = self.peers_max.max(n.min(10_000)); }
    pub fn note_first_audio(&mut self, ms: u64) { if self.first_audio_ms.is_none() { self.first_audio_ms = Some(ms); } }
    pub fn first_audio_ms(&self) -> Option<u64> { self.first_audio_ms }
    pub fn peers_max(&self) -> u32 { self.peers_max }

    /// The most specific reason wins: error > kicked > dropped > shutdown > remote > user.
    pub fn note_end_reason(&mut self, r: &str) {
        if let Some(r) = end_reason_static(r) { if self.end_reason.is_none_or(|cur| end_rank(r) > end_rank(cur)) { self.end_reason = Some(r); } }
    }

    pub fn finish(&self, end_at: i64) -> Map<String, Value> {
        let seconds = ((end_at - self.started_at) as f64 / 1000.0).max(0.0);
        let sent = most_common(&self.sent_codecs);
        let recv = most_common(&self.recv_codecs);
        let video = if (self.sent_video || self.screen_share) && sent.is_some() { sent } else { recv.or(sent) };
        let mut m = Map::new();
        m.insert("call_type".into(), json!(self.call_type));
        m.insert("duration_s_bucket".into(), json!(duration_bucket(seconds)));
        m.insert("peers_max".into(), json!(self.peers_max));
        m.insert("e2ee".into(), json!(self.e2ee));
        m.insert("audio_codec".into(), json!(most_common(&self.audio_codecs).unwrap_or_else(|| "unknown".into())));
        if let Some(v) = video { m.insert("video_codec".into(), json!(v)); }
        m.insert("sent_video".into(), json!(self.sent_video));
        m.insert("screen_share".into(), json!(self.screen_share));
        m.insert("transport".into(), json!(self.transport));
        m.insert("rtt_ms_p50".into(), json!(percentile(&self.rtt, 50.0)));
        m.insert("rtt_ms_p95".into(), json!(percentile(&self.rtt, 95.0)));
        m.insert("jitter_ms_p95".into(), json!(percentile(&self.jitter, 95.0)));
        m.insert("loss_pct_p50".into(), json!(percentile(&self.loss, 50.0)));
        m.insert("loss_pct_p95".into(), json!(percentile(&self.loss, 95.0)));
        m.insert("video_freezes".into(), json!(self.freezes));
        if !self.fps.is_empty() { m.insert("fps_p50".into(), json!(percentile(&self.fps, 50.0))); }
        m.insert("cpu_limited_s".into(), json!((self.cpu_limited_ms as f64 / 1000.0).round() as i64));
        m.insert("bw_limited_s".into(), json!((self.bw_limited_ms as f64 / 1000.0).round() as i64));
        m.insert("reconnects".into(), json!(self.reconnects));
        m.insert("e2ee_errors".into(), json!(self.e2ee_errors));
        if let Some(ms) = self.first_audio_ms { m.insert("time_to_first_audio_ms".into(), json!(ms.min(3_600_000))); }
        m.insert("end_reason".into(), json!(self.end_reason.unwrap_or("remote")));
        m
    }
}

// ── one-way audio, inbound ─────────────────────────────────────────────────────────────────────

/// An unmuted, subscribed remote mic whose packet count has not moved for this long = we are not hearing them.
pub const INBOUND_STALL_MS: i64 = 15_000;
/// Readings further apart than this are not continuous observation (suspend / frozen UI): restart.
pub const INBOUND_MAX_POLL_GAP_MS: i64 = 12_000;

#[derive(Clone, Debug)]
pub struct InboundReading { pub key: String, pub unmuted: bool, pub packets: u64, pub sfu_speaking: bool, pub other_packets: Option<u64> }

struct Watch { packets: u64, since: i64, other: Option<u64>, other_moved: bool, sfu_heard: bool }

/// Fires at most once per call. Counted at the RTP level before the E2EE cryptor, so a key mismatch
/// cannot trip it. Returns `(sfu_hears, other_flowing)` on the update that fires.
#[derive(Default)]
pub struct InboundStallDetector { state: HashMap<String, Watch>, fired: bool, last_at: Option<i64> }

impl InboundStallDetector {
    pub fn update(&mut self, readings: &[InboundReading], now: i64) -> Option<(bool, bool)> {
        if self.fired { return None; }
        if self.last_at.is_some_and(|l| now - l > INBOUND_MAX_POLL_GAP_MS) { self.state.clear(); }
        self.last_at = Some(now);
        for r in readings {
            if !r.unmuted { self.state.remove(&r.key); continue; }
            match self.state.get_mut(&r.key) {
                Some(w) if w.packets == r.packets => {
                    if let (Some(o), Some(po)) = (r.other_packets, w.other) { if o != po { w.other_moved = true; } }
                    w.other = r.other_packets;
                    if r.sfu_speaking { w.sfu_heard = true; }
                    if now - w.since >= INBOUND_STALL_MS { self.fired = true; return Some((w.sfu_heard, w.other_moved)); }
                }
                _ => { self.state.insert(r.key.clone(), Watch { packets: r.packets, since: now, other: r.other_packets, other_moved: false, sfu_heard: r.sfu_speaking }); }
            }
        }
        None
    }
}

// ── the device profile ─────────────────────────────────────────────────────────────────────────

const RAM_BUCKETS: [u32; 6] = [4, 8, 16, 32, 64, 128];
/// 15.9 -> 16, 7.7 -> 8, 5.6 -> 8; <= 4 -> 4; >= 128 -> 128.
pub fn ram_bucket(gb: f64) -> u32 {
    if gb.is_nan() || gb <= 0.0 { return 4; }
    RAM_BUCKETS.iter().copied().find(|b| gb <= f64::from(*b) * 1.05).unwrap_or(128)
}

/// Keep `[A-Za-z0-9 ._()@+/,:-]`, collapse the rest to one space, cap 64 (the server's `HW_TEXT_RE`).
pub fn hw_text(s: &str) -> String {
    let mut out = String::new();
    let mut gap = false;
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '(' | ')' | '@' | '+' | '/' | ',' | ':' | '-') { if gap && !out.is_empty() { out.push(' '); } gap = false; out.push(c); }
        else { gap = true; }
    }
    let s: String = out.chars().take(64).collect();
    if s.trim().is_empty() { "unknown".into() } else { s.trim().to_owned() }
}

/// A wire token over `[0-9A-Za-z._-]` (+ `()` for os_version), runs of anything else become a dot.
pub fn wire_token(s: &str, max: usize, parens: bool) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let ok = c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') || (parens && matches!(c, '(' | ')'));
        if ok { out.push(c); } else if !out.ends_with('.') { out.push('.'); }
    }
    let out: String = out.trim_matches('.').chars().take(max).collect();
    if out.is_empty() { "unknown".into() } else { out }
}

#[derive(Clone, Debug, Default)]
pub struct ProfileInput {
    pub os_version: String,
    pub build_commit: String,
    pub arch: String,
    /// SoC / CPU class (`Qualcomm SM8550`), never a serial or a person's handset name.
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
    /// `ethernet` | `wifi` | `cellular` | anything else -> `unknown`.
    pub network_type: String,
    pub locale: String,
}

/// The profile fields (no envelope), clamped into the server's ranges.
pub fn build_profile(i: &ProfileInput) -> Map<String, Value> {
    let commit = if Regex::new(r"^(?:[0-9a-f]{7,40}(?:-dirty)?|unknown)$").unwrap().is_match(&i.build_commit) { i.build_commit.as_str() } else { "unknown" };
    let lang: String = i.locale.chars().take(2).collect::<String>().to_ascii_lowercase();
    let net = match i.network_type.as_str() { "ethernet" | "wifi" | "cellular" => i.network_type.as_str(), _ => "unknown" };
    let mut m = Map::new();
    m.insert("build_commit".into(), json!(commit));
    m.insert("os_version".into(), json!(wire_token(&i.os_version, 64, true)));
    m.insert("arch".into(), json!(wire_token(&i.arch, 16, false)));
    m.insert("cpu_model_class".into(), json!(hw_text(&i.cpu_model_class)));
    m.insert("cpu_cores".into(), json!(i.cpu_cores.min(1024)));
    m.insert("ram_gb_bucket".into(), json!(ram_bucket(i.ram_gb)));
    m.insert("gpu_vendor".into(), json!(hw_text(&i.gpu_vendor)));
    m.insert("gpu_renderer".into(), json!(hw_text(&i.gpu_renderer)));
    m.insert("gpu_driver".into(), json!("unknown"));
    m.insert("gpu_accel".into(), json!(i.gpu_accel));
    m.insert("displays".into(), json!(i.displays.clamp(1, 32)));
    m.insert("max_scale_factor".into(), json!(((if i.max_scale_factor.is_finite() { i.max_scale_factor } else { 1.0 }).clamp(0.25, 16.0) * 100.0).round() / 100.0));
    m.insert("audio_inputs".into(), json!(i.audio_inputs.min(256)));
    m.insert("audio_outputs".into(), json!(i.audio_outputs.min(256)));
    // The server's audio_api enum has no Android / iOS entry (aaudio, oboe, avaudiosession): `unknown`.
    m.insert("audio_api".into(), json!("unknown"));
    m.insert("webcam_count".into(), json!(i.camera_count.min(64)));
    m.insert("network_type".into(), json!(net));
    m.insert("locale_lang".into(), json!(if lang.len() == 2 && lang.bytes().all(|b| b.is_ascii_lowercase()) { lang } else { "xx".into() }));
    // Electron / Chromium versions do not exist here; the server accepts `unknown` for both.
    m.insert("electron".into(), json!("unknown"));
    m.insert("chrome".into(), json!("unknown"));
    m
}

// ── rating cadence (desktop `settings.ts` decideRatingPrompt) ──────────────────────────────────

pub const RATING_MIN_CALL_S: f64 = 30.0;
pub const RATING_EVERY_N_CALLS: u32 = 25;
pub const RATING_MIN_GAP_MS: i64 = 10 * 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RatingLedger { pub since: u32, pub last_shown_at: i64 }

/// Whether THIS call (just ended) gets the card, and the ledger after: every 25th eligible (>= 30 s)
/// call, never the first, never twice within 10 minutes.
pub fn decide_rating_prompt(l: RatingLedger, call_seconds: f64, now: i64) -> (bool, RatingLedger) {
    if !(call_seconds >= RATING_MIN_CALL_S) { return (false, l); }
    let too_soon = l.last_shown_at > 0 && now - l.last_shown_at < RATING_MIN_GAP_MS;
    let due = l.since + 1 >= RATING_EVERY_N_CALLS;
    if due && !too_soon { (true, RatingLedger { since: 0, last_shown_at: now }) } else { (false, RatingLedger { since: l.since + 1, last_shown_at: l.last_shown_at }) }
}

pub fn parse_ledger(raw: Option<&str>) -> RatingLedger {
    let Some(v) = raw.and_then(|r| serde_json::from_str::<Value>(r).ok()) else { return RatingLedger::default() };
    RatingLedger {
        since: v["since"].as_u64().map(|n| n.min(1000) as u32).unwrap_or(0),
        last_shown_at: v["lastShownAt"].as_i64().filter(|n| *n >= 0).unwrap_or(0),
    }
}

pub fn ledger_json(l: RatingLedger) -> String { json!({ "since": l.since, "lastShownAt": l.last_shown_at }).to_string() }

// ── delivery-diagnostics bridge (desktop `bridges.ts` deliveryEntryToBeta) ─────────────────────

/// A delivery failure recorded by `diagnostics::record_delivery` -> the beta event it becomes.
pub fn delivery_to_beta(kind: &str, message: &str) -> Option<(&'static str, Map<String, Value>)> {
    let code = enumish(&crate::diagnostics::code_of(message), 48);
    let mut d = Map::new();
    if let Some(c) = &code { d.insert("code".into(), json!(c)); }
    let (k, stage): (&'static str, Option<&str>) = match kind {
        "message_decrypt" => { d.insert("scope".into(), json!("dm")); ("key_decrypt_failed", None) }
        "message_send" => ("msg_send_failed", Some("send")),
        "message_persist" => ("msg_fetch_gap", Some("persist")),
        _ if message.starts_with("pull failed") => ("msg_fetch_gap", Some("pull")),
        _ => return None,
    };
    if let Some(s) = stage { d.insert("stage".into(), json!(s)); }
    Some((k, d))
}

// ── the process-wide reporter + engine glue ────────────────────────────────────────────────────

static REPORTER: OnceLock<Mutex<Reporter>> = OnceLock::new();
fn reporter() -> std::sync::MutexGuard<'static, Reporter> {
    REPORTER.get_or_init(|| Mutex::new(Reporter::new(cl_crypto::channel::random_uuid()))).lock().unwrap_or_else(|e| e.into_inner())
}

pub fn configure(app_version: &str, platform: &str) { reporter().configure(app_version, platform) }
pub fn set_server_enabled(on: bool) { reporter().set_server(on) }
pub fn set_local_enabled(on: bool) { reporter().set_local(on) }
pub fn set_signed_in(on: bool) { reporter().set_signed_in(on) }
pub fn gates() -> (Gates, bool) { let r = reporter(); (r.gates(), r.paused()) }
pub fn is_active() -> bool { reporter().active() }
pub fn send_profile(core: Map<String, Value>) { reporter().send_profile(core) }
pub fn session_id() -> String { reporter().session_id.clone() }
pub fn queued() -> u32 { reporter().queued() as u32 }

/// Report one event (no-op unless active). Safe from anywhere; never panics.
pub fn report(kind: &str, detail: Option<&Map<String, Value>>, message: Option<&str>) -> bool {
    reporter().report(kind, detail, message, cl_net::api::now_ms())
}

/// Called by `diagnostics::record_delivery` for every delivery failure.
pub fn on_delivery(kind: &str, message: &str) {
    if !is_active() { return; }
    if let Some((k, d)) = delivery_to_beta(kind, message) { report(k, Some(&d), None); }
}

static CALL: Mutex<Option<(CallAccumulator, InboundStallDetector)>> = Mutex::new(None);
/// The queued summary id the card's rating attaches to (toggle on).
static CARD_ID: Mutex<Option<String>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// Local, memory-only record of the call (desktop `callEventLog` + `webrtcRing`): what a manual
/// "Report call quality" / a low-rating report carries. Never sent by itself; cleared on sign-out.
const MAX_CALL_EVENTS: usize = 300;
const MAX_RING_SAMPLES: usize = 120;
static CALL_LOG: Mutex<VecDeque<(i64, String, Map<String, Value>)>> = Mutex::new(VecDeque::new());
static RING: Mutex<(VecDeque<(i64, CallSample)>, Option<i64>)> = Mutex::new((VecDeque::new(), None));

pub fn call_begin(call_type: &str, e2ee: bool, now: i64) {
    *lock(&CALL) = Some((CallAccumulator::new(call_type, e2ee, now), InboundStallDetector::default()));
    *lock(&CARD_ID) = None;
    lock(&CALL_LOG).clear();
    *lock(&RING) = (VecDeque::new(), None);
}
pub fn call_active() -> bool { lock(&CALL).is_some() }
pub fn call_sample(s: &CallSample, now: i64) {
    if let Some((a, _)) = lock(&CALL).as_mut() { a.on_sample(s, now); }
    let mut r = lock(&RING);
    r.0.push_back((now, s.clone()));
    while r.0.len() > MAX_RING_SAMPLES { r.0.pop_front(); }
}
/// One entry of the call event log (`call_join`, `ice_route`, `reconnecting`, ...). Detail follows the
/// beta rules (enums / numbers / bools only). `reconnecting` and `e2ee_decrypt_error` also count in the
/// summary and become beta events when active.
pub fn call_event(kind: &str, detail: Option<&Map<String, Value>>, now: i64) {
    let ok = !kind.is_empty() && kind.len() <= 40 && kind.as_bytes()[0].is_ascii_lowercase() && kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if !ok { return; }
    if let Some((a, _)) = lock(&CALL).as_mut() { a.on_event(kind); }
    let d = detail.and_then(sanitize_detail).unwrap_or_default();
    { let mut l = lock(&CALL_LOG); l.push_back((now, kind.to_owned(), d.clone())); while l.len() > MAX_CALL_EVENTS { l.pop_front(); } }
    match kind {
        "reconnecting" => { report("call_reconnect", None, None); }
        "e2ee_decrypt_error" => { let mut x = Map::new(); x.insert("scope".into(), json!("media")); x.insert("count".into(), json!(1)); report("call_e2ee_error", Some(&x), None); }
        _ => {}
    }
}

/// `webrtc` + `call_events` for a manual report's payload (desktop `bundle.ts`): the last ~10 minutes
/// of samples and the event log, tracks as placeholders only. `None` when there was no call this session.
pub fn report_extras(now: i64) -> Option<(Value, Value)> {
    let (samples, ended) = { let r = lock(&RING); (r.0.clone(), r.1) };
    let events = lock(&CALL_LOG).clone();
    if samples.is_empty() && events.is_empty() { return None; }
    let active = call_active();
    let rows: Vec<Value> = samples.iter().map(|(t, s)| {
        let mut inbound = vec![];
        if s.jitter_ms.is_some() || s.audio_codec.is_some() { inbound.push(json!({ "kind": "audio", "track": "remote-audio-1", "codec": s.audio_codec, "jitter_ms": s.jitter_ms })); }
        if s.fps.is_some() || s.video_codec_recv.is_some() { inbound.push(json!({ "kind": "video", "track": "remote-video-1", "codec": s.video_codec_recv, "fps": s.fps })); }
        let mut outbound = vec![];
        if s.audio_codec.is_some() { outbound.push(json!({ "kind": "audio", "track": "self-mic", "codec": s.audio_codec })); }
        if s.sent_video { outbound.push(outbound_camera_row(s)); }
        json!({ "t_s": ((*t - now) as f64 / 100.0).round() / 10.0, "outbound": outbound, "inbound": inbound,
            "transport": { "rtt_ms": s.rtt_ms, "packet_loss_pct": s.loss_pct } })
    }).collect();
    let mut webrtc = json!({ "call_active": active, "samples": rows });
    if !active { if let Some(e) = ended { webrtc["seconds_since_call_end"] = json!(((now - e).max(0) / 1000)); } }
    let evs: Vec<Value> = events.iter().map(|(t, k, d)| {
        let mut e = json!({ "t_s": ((*t - now) as f64 / 100.0).round() / 10.0, "event": k });
        if !d.is_empty() { e["detail"] = Value::Object(d.clone()); }
        e
    }).collect();
    Some((webrtc, Value::Array(evs)))
}
pub fn call_peers(n: u32) { if let Some((a, _)) = lock(&CALL).as_mut() { a.note_peers(n); } }
pub fn call_first_audio(ms: u64) { if let Some((a, _)) = lock(&CALL).as_mut() { a.note_first_audio(ms); } }
pub fn call_end_reason(r: &str) { if let Some((a, _)) = lock(&CALL).as_mut() { a.note_end_reason(r); } }
pub fn call_inbound(readings: &[InboundReading], now: i64) -> Option<(bool, bool)> { lock(&CALL).as_mut().and_then(|(_, d)| d.update(readings, now)) }

/// What the app learns when a call ends.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallEnd {
    pub show_card: bool,
    /// Always false now (the toggle-off "held summary" path is gone); kept so the app bindings do not change.
    pub held: bool,
}

impl Engine {
    const LEDGER_KEY: &'static str = "beta_diag.rating_ledger";
    const ENABLED_KEY: &'static str = "beta_diag.enabled";

    /// Opt-in: only an explicit "true" turns it on. Unreadable -> off.
    pub fn beta_enabled(&self) -> bool { self.setting(Self::ENABLED_KEY).is_some_and(|v| v == "true") }
    pub fn set_beta_enabled(&self, on: bool) {
        let _ = self.set_setting(Self::ENABLED_KEY, Some(if on { "true" } else { "false" }));
        set_local_enabled(on);
    }

    /// Sign-in / boot: this account's toggle becomes the local gate, and the signed-in gate opens.
    pub fn beta_start(&self, app_version: &str, platform: &str) {
        configure(app_version, platform);
        set_local_enabled(self.beta_enabled());
        set_signed_in(true);
    }

    /// Sign-out / account switch: nothing is sent or kept for the account that left.
    pub fn beta_stop(&self) {
        set_signed_in(false);
        set_local_enabled(false);
        *lock(&CALL) = None;
        *lock(&CARD_ID) = None;
        lock(&CALL_LOG).clear();
        *lock(&RING) = (VecDeque::new(), None);
    }

    /// Call end: build the summary and queue it when active, decide the card. Not active (toggle off, server switch off or signed
    /// out): nothing is queued, NO card is offered and the cadence does not move.
    pub fn beta_call_end(&self, now: i64) -> CallEnd {
        let Some((acc, _)) = lock(&CALL).take() else { return CallEnd::default() };
        lock(&RING).1 = Some(now);
        let seconds = ((now - acc.started_at) as f64 / 1000.0).max(0.0);
        let summary = acc.finish(now);
        let measured = acc.has_metrics();
        let mut id = None;
        {
            let mut r = reporter();
            if !r.active() { return CallEnd::default(); }
            if measured { id = r.send_call_summary(summary); }
        }
        let ledger = parse_ledger(self.setting(Self::LEDGER_KEY).as_deref());
        let (show, next) = decide_rating_prompt(ledger, seconds, now);
        // Nothing measured: the call still counts toward the cadence, but there is no summary to rate.
        let show = show && measured;
        let _ = self.set_setting(Self::LEDGER_KEY, Some(&ledger_json(next)));
        *lock(&CARD_ID) = if show { id } else { None };
        CallEnd { show_card: show, held: false }
    }

    /// The person submitted a rating: it rides the queued summary (toggle on). Nothing else is ever uploaded for a rating.
    /// Returns whether it was handed on.
    pub async fn beta_submit_rating(&self, rating: u8, tags: Vec<String>) -> bool {
        let Some(id) = lock(&CARD_ID).take() else { return false };
        let ok = reporter().rate_call(&id, rating, &tags);
        self.beta_flush().await;
        ok
    }

    /// The card was dismissed or went away.
    pub fn beta_dismiss_card(&self) { *lock(&CARD_ID) = None; }

    /// Send what is queued, in order (profile, summaries, events). One run at a time; a retryable
    /// failure keeps the rest for the next tick; refusals are dropped quietly (see module docs).
    pub async fn beta_flush(&self) {
        static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if BUSY.swap(true, std::sync::atomic::Ordering::AcqRel) { return; }
        for _ in 0..40 {
            let Some(job) = reporter().next_job(cl_net::api::now_ms()) else { break };
            let path = format!("/diagnostics/beta/{}", job.route);
            let res: std::result::Result<Value, _> = self.api.request(cl_net::reqwest::Method::POST, &path, Some(&job.body), true).await;
            let outcome = match &res { Ok(_) => Outcome::Ok, Err(e) => classify(e.status()) };
            if !reporter().complete(job.token, outcome) { break; }
        }
        BUSY.store(false, std::sync::atomic::Ordering::Release);
    }

    /// Dev builds only (the app gates the button): make the next eligible call the 25th.
    pub fn beta_debug_arm_rating(&self) {
        let _ = self.set_setting(Self::LEDGER_KEY, Some(&ledger_json(RatingLedger { since: RATING_EVERY_N_CALLS - 1, last_shown_at: 0 })));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_reporter() -> Reporter {
        let mut r = Reporter::new("11111111-2222-4333-8444-555555555555".into());
        r.configure("0.2.0", "android");
        r.set_server(true); r.set_local(true); r.set_signed_in(true);
        r
    }
    fn obj(v: Value) -> Map<String, Value> { v.as_object().unwrap().clone() }

    #[test]
    fn detail_rules_drop_never_coerce() {
        let d = obj(json!({
            "stage": "post", "code": "HTTP_403", "n": 3, "ratio": 1.23456, "ok": true,
            "Bad Key": "x", "name": "pat@example.com", "id": "3f9a12bc-1111-2222-3333-444455556666",
            "blob": "0123456789abcdef0123456789", "sid": "PA_abcdef123", "nested": {"a": 1}, "list": [1], "nul": null,
        }));
        let s = sanitize_detail(&d).unwrap();
        assert_eq!(s.get("stage"), Some(&json!("post")));
        assert_eq!(s.get("n"), Some(&json!(3)));
        assert_eq!(s.get("ratio"), Some(&json!(1.23)));
        assert_eq!(s.get("ok"), Some(&json!(true)));
        for gone in ["Bad Key", "name", "id", "blob", "sid", "nested", "list", "nul"] { assert!(!s.contains_key(gone), "{gone} survived"); }
        assert!(sanitize_detail(&obj(json!({"name": "has space"}))).is_none());
        let many: Map<String, Value> = (0..30).map(|i| (format!("k{i}"), json!(i))).collect();
        assert_eq!(sanitize_detail(&many).unwrap().len(), MAX_DETAIL_KEYS);
    }

    #[test]
    fn message_is_scrubbed_capped_and_only_for_unhandled_error() {
        let mut r = active_reporter();
        r.report("unhandled_error", None, Some("crash for pat@example.com at 10.0.0.1 id 3f9a12bc-1111-2222-3333-444455556666"), 1000);
        r.report("msg_send_failed", None, Some("free text must not travel"), 1000);
        assert_eq!(r.queue.len(), 2);
        let m = r.queue[0].message.clone().unwrap();
        assert!(!m.contains("pat@") && !m.contains("10.0.0.1") && !m.contains("3f9a12bc"), "{m}");
        assert!(r.queue[1].message.is_none());
        assert!(scrub_message(&"a b ".repeat(400)).chars().count() <= MAX_MESSAGE);
    }

    #[test]
    fn nothing_is_collected_unless_all_three_gates_are_open() {
        for (srv, loc, si) in [(false, true, true), (true, false, true), (true, true, false), (false, false, false)] {
            let mut r = Reporter::new("s".into());
            r.set_server(srv); r.set_local(loc); r.set_signed_in(si);
            r.report("msg_send_failed", None, None, 1);
            r.send_profile(obj(json!({"cpu_cores": 4})));
            assert!(r.send_call_summary(obj(json!({"call_type": "dm"}))).is_none());
            assert_eq!(r.queued(), 0, "gates {srv}/{loc}/{si} queued something");
            assert!(r.next_job(2).is_none());
        }
    }

    #[test]
    fn turning_a_gate_off_drops_what_is_queued() {
        let mut r = active_reporter();
        r.report("msg_send_failed", None, None, 1);
        r.send_profile(obj(json!({"cpu_cores": 4})));
        assert!(r.queued() >= 2);
        r.set_local(false);
        assert_eq!(r.queued(), 0);
        assert!(r.next_job(5).is_none());
        r.set_local(true);
        assert_eq!(r.queued(), 0, "turning it back on does not resurrect it");
    }

    #[test]
    fn unknown_kind_is_refused_locally() {
        let mut r = active_reporter();
        r.report("some_new_kind", None, None, 1);
        r.report("robot_dm_failed", None, None, 1);
        assert_eq!(r.queue.len(), 0);
    }

    #[test]
    fn identical_events_fold_into_one_counted_followup() {
        let mut r = active_reporter();
        let d = obj(json!({"stage": "post", "code": "HTTP_500"}));
        for i in 0..5 { r.report("msg_send_failed", Some(&d), None, 1000 + i); }
        assert_eq!(r.queue.len(), 1, "repeats are held back");
        r.report("msg_send_failed", Some(&d), None, 1000 + DEDUPE_WINDOW_MS + 1);
        // window closed: the 4 repeats became one follow-up carrying count, then the new first event
        let counted: Vec<_> = r.queue.iter().filter_map(|p| p.detail.as_ref()?.get("count")).collect();
        assert_eq!(counted, vec![&json!(4)]);
        assert_eq!(r.queue.len(), 3);
    }

    #[test]
    fn hourly_cap_and_queue_bound() {
        let mut r = active_reporter();
        for i in 0..400 { r.report("app_freeze", Some(&obj(json!({"ms": 1000 + i, "phase": format!("p{i}")}))), None, 5_000 + i as i64); }
        assert!(r.queue.len() <= MAX_QUEUE);
        assert_eq!(r.sent_times.len(), HOURLY_CAP);
    }

    #[test]
    fn events_body_matches_the_contract() {
        let mut r = active_reporter();
        r.report("key_decrypt_failed", Some(&obj(json!({"scope": "dm", "code": "HTTP_403"}))), None, 1_700_000_000_000);
        let job = r.next_job(1_700_000_001_000).unwrap();
        assert_eq!(job.route, "events");
        let b = &job.body;
        assert_eq!(b["schema"], 1);
        assert_eq!(b["platform"], "android");
        assert_eq!(b["app_version"], "0.2.0");
        assert_eq!(b["session_id"], "11111111-2222-4333-8444-555555555555");
        let e = &b["events"][0];
        assert_eq!(e["kind"], "key_decrypt_failed");
        assert!(e["at"].as_str().unwrap().ends_with('Z'));
        assert_eq!(e["fingerprint"].as_str().unwrap().len(), 64);
        assert!(e.get("message").is_none());
        // only the contract's keys exist anywhere in the body
        let keys: Vec<_> = b.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, vec!["schema", "session_id", "app_version", "platform", "events"]);
    }

    #[test]
    fn refusals_pause_quietly_after_two() {
        let mut r = active_reporter();
        r.report("msg_send_failed", None, None, 1);
        let j = r.next_job(2).unwrap();
        assert!(r.complete(j.token, Outcome::Refused), "first refusal: batch dropped, keep going");
        assert!(!r.paused());
        r.report("ws_churn", None, None, 3);
        let j = r.next_job(4).unwrap();
        assert!(!r.complete(j.token, Outcome::Refused));
        assert!(r.paused() && !r.active());
        r.report("msg_send_failed", None, None, 5);
        assert!(r.next_job(6).is_none(), "paused for the rest of the process");
        assert_eq!(r.queued(), 0);
    }

    #[test]
    fn an_accepted_batch_resets_the_refusal_count() {
        let mut r = active_reporter();
        r.report("msg_send_failed", None, None, 1);
        let j = r.next_job(2).unwrap(); r.complete(j.token, Outcome::Refused);
        r.report("ws_churn", None, None, 3);
        let j = r.next_job(4).unwrap(); r.complete(j.token, Outcome::Ok);
        r.report("app_freeze", None, None, 5);
        let j = r.next_job(6).unwrap(); r.complete(j.token, Outcome::Refused);
        assert!(!r.paused());
    }

    #[test]
    fn retryable_failures_keep_the_queue() {
        let mut r = active_reporter();
        r.report("msg_send_failed", None, None, 1);
        let j = r.next_job(2).unwrap();
        assert!(!r.complete(j.token, Outcome::Retry));
        assert_eq!(r.queue.len(), 1);
        assert!(r.next_job(3).is_some(), "available again next tick");
        assert_eq!(classify(None), Outcome::Retry);
        assert_eq!(classify(Some(429)), Outcome::Retry);
        assert_eq!(classify(Some(503)), Outcome::Retry);
        assert_eq!(classify(Some(408)), Outcome::Retry);
        assert_eq!(classify(Some(400)), Outcome::Refused);
        assert_eq!(classify(Some(204)), Outcome::Ok);
    }

    #[test]
    fn profile_goes_once_and_only_again_when_it_changes() {
        let mut r = active_reporter();
        let p = build_profile(&ProfileInput { os_version: "14(sdk34)".into(), build_commit: "abcdef1".into(), arch: "arm64-v8a".into(), cpu_cores: 8, ram_gb: 7.6, displays: 1, max_scale_factor: 2.625, locale: "en-US".into(), network_type: "wifi".into(), ..Default::default() });
        r.send_profile(p.clone());
        let j = r.next_job(1).unwrap();
        assert_eq!(j.route, "profile");
        r.complete(j.token, Outcome::Ok);
        r.send_profile(p.clone());
        assert!(r.next_job(2).is_none(), "unchanged: not resent");
        let mut p2 = p; p2.insert("cpu_cores".into(), json!(6));
        r.send_profile(p2);
        assert!(r.next_job(3).is_some());
    }

    #[test]
    fn profile_fields_fit_the_server_validators() {
        let p = build_profile(&ProfileInput {
            os_version: "14 (sdk 34)!".into(), build_commit: "not-a-sha".into(), arch: "x86_64".into(), cpu_model_class: "Qualcomm® SM8550 \u{1F600}".into(),
            cpu_cores: 99_999, ram_gb: 5.6, gpu_vendor: "".into(), gpu_renderer: "Adreno (TM) 740".into(), gpu_accel: true, displays: 0, max_scale_factor: f64::NAN,
            audio_inputs: 3, audio_outputs: 4, camera_count: 2, network_type: "satellite".into(), locale: "fil".into(),
        });
        let s = |k: &str| p[k].as_str().unwrap().to_owned();
        assert!(Regex::new(r"^[0-9A-Za-z._()+~-]{1,64}$").unwrap().is_match(&s("os_version")), "{}", s("os_version"));
        assert_eq!(s("os_version"), "14.(sdk.34)");
        assert_eq!(s("build_commit"), "unknown");
        assert!(Regex::new(r"^[A-Za-z0-9_-]{1,16}$").unwrap().is_match(&s("arch")));
        for k in ["cpu_model_class", "gpu_vendor", "gpu_renderer"] { assert!(Regex::new(r"^[A-Za-z0-9 ._()@+/,:-]{0,64}$").unwrap().is_match(&s(k)), "{k}={}", s(k)); }
        assert_eq!(s("gpu_vendor"), "unknown");
        assert_eq!(p["cpu_cores"], 1024);
        assert_eq!(p["ram_gb_bucket"], 8);
        assert_eq!(p["displays"], 1);
        assert_eq!(p["max_scale_factor"], 1.0);
        assert_eq!(s("network_type"), "unknown");
        assert_eq!(s("locale_lang"), "fi", "first two letters, like desktop");
        assert_eq!(s("audio_api"), "unknown");
        assert_eq!((s("electron"), s("chrome")), ("unknown".into(), "unknown".into()));
        assert_eq!(build_profile(&ProfileInput { locale: "1x".into(), ..Default::default() })["locale_lang"], "xx");
        // the exact key set the server's DTO whitelists (forbidNonWhitelisted rejects any extra)
        let mut keys: Vec<_> = p.keys().cloned().collect(); keys.sort();
        let mut want = vec!["build_commit","os_version","arch","cpu_model_class","cpu_cores","ram_gb_bucket","gpu_vendor","gpu_renderer","gpu_driver","gpu_accel","displays","max_scale_factor","audio_inputs","audio_outputs","audio_api","webcam_count","network_type","locale_lang","electron","chrome"];
        want.sort();
        assert_eq!(keys, want);
    }

    #[test]
    fn ram_buckets() {
        assert_eq!([ram_bucket(0.0), ram_bucket(3.9), ram_bucket(7.7), ram_bucket(15.9), ram_bucket(24.0), ram_bucket(500.0)], [4, 4, 8, 16, 32, 128]);
    }

    fn sample(rtt: f64, loss: f64) -> CallSample { CallSample { rtt_ms: Some(rtt), loss_pct: Some(loss), jitter_ms: Some(rtt / 10.0), audio_codec: Some("opus".into()), ..Default::default() } }

    #[test]
    fn a_published_camera_that_sends_nothing_is_visible_in_the_report() {
        let dead = CallSample { sent_video: true, video_codec_sent: Some("VP8".into()), sent_fps: Some(0.0), sent_frames_encoded: Some(412),
            sent_width: Some(1280), sent_height: Some(720), sent_bytes_delta: Some(0), capturer: Some("no_frames".into()), ..Default::default() };
        let r = outbound_camera_row(&dead);
        assert_eq!(r["track"], "self-camera");
        assert_eq!(r["fps"], 0.0);
        assert_eq!(r["frames_encoded"], 412);
        assert_eq!(r["frame_width"], 1280);
        assert_eq!(r["frame_height"], 720);
        assert_eq!(r["bytes_sent_delta"], 0);
        assert_eq!(r["capturer"], "no_frames");
        // Old clients / no stats: the row is what it was (codec + limitation only), and an unknown capturer word is dropped.
        let old = outbound_camera_row(&CallSample { sent_video: true, video_codec_sent: Some("VP8".into()), capturer: Some("Front camera 0".into()), ..Default::default() });
        assert!(old.get("fps").is_none() && old.get("capturer").is_none() && old.get("bytes_sent_delta").is_none());
    }

    #[test]
    fn call_summary_is_computed_from_samples() {
        let mut a = CallAccumulator::new("dm", true, 0);
        for (i, rtt) in [20.0, 30.0, 40.0, 200.0].into_iter().enumerate() { a.on_sample(&sample(rtt, i as f64), (i as i64 + 1) * 5000); }
        a.on_sample(&CallSample { limitation: Some("cpu".into()), sent_video: true, video_codec_sent: Some("VP8".into()), route: Some(("udp".into(), false)), ..Default::default() }, 25_000);
        a.on_sample(&CallSample { limitation: Some("bandwidth".into()), ..Default::default() }, 30_000);
        for e in ["reconnecting", "freeze_start", "freeze_start", "e2ee_decrypt_error", "something_else"] { a.on_event(e); }
        a.note_peers(3); a.note_peers(1); a.note_first_audio(420); a.note_first_audio(9);
        a.note_end_reason("user"); a.note_end_reason("dropped"); a.note_end_reason("remote");
        let s = a.finish(95_000);
        assert_eq!(s["call_type"], "dm");
        assert_eq!(s["duration_s_bucket"], 60);
        assert_eq!(s["peers_max"], 3);
        assert_eq!(s["e2ee"], true);
        assert_eq!(s["audio_codec"], "opus");
        assert_eq!(s["video_codec"], "vp8");
        assert_eq!(s["sent_video"], true);
        assert_eq!(s["transport"], "udp");
        assert_eq!(s["rtt_ms_p50"], 30.0);
        assert_eq!(s["rtt_ms_p95"], 200.0);
        assert_eq!(s["video_freezes"], 2);
        assert_eq!(s["reconnects"], 1);
        assert_eq!(s["e2ee_errors"], 1);
        assert_eq!(s["cpu_limited_s"], 5);
        assert_eq!(s["bw_limited_s"], 5);
        assert_eq!(s["time_to_first_audio_ms"], 420);
        assert_eq!(s["end_reason"], "dropped", "most specific reason wins");
        assert!(s.get("fps_p50").is_none(), "absent when no video was received");
    }

    #[test]
    fn call_summary_has_every_field_the_server_requires_for_insert() {
        let s = CallAccumulator::new("channel", false, 0).finish(1000);
        for k in ["call_type","duration_s_bucket","peers_max","e2ee","audio_codec","sent_video","screen_share","transport","rtt_ms_p50","rtt_ms_p95","jitter_ms_p95","loss_pct_p50","loss_pct_p95","video_freezes","cpu_limited_s","bw_limited_s","reconnects","e2ee_errors","end_reason"] {
            assert!(s.contains_key(k), "missing {k}");
        }
        assert_eq!(s["duration_s_bucket"], 0);
        assert_eq!(s["end_reason"], "remote");
        assert_eq!(CallAccumulator::new("voice", false, 0).finish(0)["call_type"], "dm", "an unknown type never reaches the wire");
    }

    #[test]
    fn a_call_with_nothing_measured_has_no_metrics() {
        let mut a = CallAccumulator::new("dm", true, 0);
        assert!(!a.has_metrics());
        a.on_sample(&CallSample { audio_codec: Some("opus".into()), ..Default::default() }, 1000);
        assert!(!a.has_metrics(), "a codec alone is not a measurement");
        a.on_sample(&CallSample { rtt_ms: Some(30.0), ..Default::default() }, 6000);
        assert!(a.has_metrics());
    }

    #[test]
    fn sample_gaps_do_not_count_as_limited_time() {
        let mut a = CallAccumulator::new("dm", true, 0);
        let lim = CallSample { limitation: Some("cpu".into()), ..Default::default() };
        a.on_sample(&lim, 0); a.on_sample(&lim, 5_000); a.on_sample(&lim, 600_000); // device slept
        assert_eq!(a.finish(600_000)["cpu_limited_s"], 5);
    }

    #[test]
    fn duration_buckets_and_transport() {
        assert_eq!([duration_bucket(0.0), duration_bucket(29.9), duration_bucket(30.0), duration_bucket(299.0), duration_bucket(7200.0), duration_bucket(99999.0)], [0, 0, 30, 60, 7200, 7200]);
        assert_eq!(transport_from_route("udp", true), "turn_udp");
        assert_eq!(transport_from_route("tls", true), "turn_tcp");
        assert_eq!(transport_from_route("tcp", false), "tcp");
        assert_eq!(transport_from_route("", false), "unknown");
        assert_eq!(percentile(&[], 95.0), 0.0);
    }

    #[test]
    fn rating_rides_the_queued_summary_then_goes_alone() {
        let mut r = active_reporter();
        let id = r.send_call_summary(CallAccumulator::new("dm", true, 0).finish(40_000)).unwrap();
        assert!(r.rate_call(&id, 2, &["echo".into(), "echo".into(), "bogus".into(), "lag".into()]));
        let j = r.next_job(1).unwrap();
        assert_eq!(j.route, "call-summary");
        assert_eq!(j.body["rating"], 2);
        assert_eq!(j.body["rating_tags"], json!(["echo", "lag"]));
        assert!(j.body.get("call_type").is_some(), "one request: summary + rating");
        r.complete(j.token, Outcome::Ok);
        // a second rating after the summary went out is a rating-only body under the same id
        assert!(r.rate_call(&id, 4, &[]));
        let j = r.next_job(2).unwrap();
        assert_eq!(j.body["call_summary_id"], id.as_str());
        assert!(j.body.get("call_type").is_none() && j.body["rating"] == 4);
        assert!(!r.rate_call(&id, 9, &[]) && !r.rate_call("nope", 3, &[]));
    }

    #[test]
    fn rating_cadence_matches_desktop() {
        let t0 = 1_000_000_000_000i64;
        let mut l = RatingLedger::default();
        for i in 0..24 { let (show, n) = decide_rating_prompt(l, 60.0, t0 + i); assert!(!show, "call {i}"); l = n; }
        assert_eq!(l.since, 24);
        assert!(!decide_rating_prompt(l, 29.9, t0).0, "short calls never count");
        let (show, l2) = decide_rating_prompt(l, 60.0, t0 + 100);
        assert!(show && l2.since == 0 && l2.last_shown_at == t0 + 100, "the 25th");
        // due again but within 10 minutes of the last card: wait
        let due = RatingLedger { since: 24, last_shown_at: t0 };
        assert!(!decide_rating_prompt(due, 60.0, t0 + RATING_MIN_GAP_MS - 1).0);
        assert!(decide_rating_prompt(due, 60.0, t0 + RATING_MIN_GAP_MS).0);
        assert!(!decide_rating_prompt(RatingLedger::default(), 600.0, t0).0, "never the first call");
        assert_eq!(parse_ledger(Some(&ledger_json(l2))), l2);
        assert_eq!(parse_ledger(Some("garbage")), RatingLedger::default());
        assert_eq!(parse_ledger(Some(r#"{"since":99999,"lastShownAt":-5}"#)), RatingLedger { since: 1000, last_shown_at: 0 });
    }

    #[test]
    fn inbound_stall_needs_fifteen_continuous_seconds_and_fires_once() {
        let mut d = InboundStallDetector::default();
        let rd = |p: u64, unmuted: bool| InboundReading { key: "t1".into(), unmuted, packets: p, sfu_speaking: false, other_packets: None };
        assert!(d.update(&[rd(100, true)], 0).is_none());
        assert!(d.update(&[rd(100, true)], 5_000).is_none());
        assert!(d.update(&[rd(100, true)], 10_000).is_none());
        assert!(d.update(&[rd(100, true)], 15_000).is_some());
        assert!(d.update(&[rd(100, true)], 20_000).is_none(), "once per call");
        let mut d = InboundStallDetector::default();
        d.update(&[rd(100, true)], 0); d.update(&[rd(101, true)], 8_000);
        assert!(d.update(&[rd(101, true)], 16_000).is_none(), "moved at 8 s: the clock restarted");
        let mut d = InboundStallDetector::default();
        d.update(&[rd(100, false)], 0);
        assert!(d.update(&[rd(100, false)], 30_000).is_none(), "a muted mic is not a stall");
        let mut d = InboundStallDetector::default();
        d.update(&[rd(100, true)], 0);
        assert!(d.update(&[rd(100, true)], 60_000).is_none(), "a 60 s gap is a suspended device, not evidence");
    }

    #[test]
    fn stall_reports_what_else_was_flowing() {
        let mut d = InboundStallDetector::default();
        let mk = |other: u64, speaking: bool| InboundReading { key: "t".into(), unmuted: true, packets: 7, sfu_speaking: speaking, other_packets: Some(other) };
        d.update(&[mk(10, false)], 0); d.update(&[mk(20, true)], 5_000); d.update(&[mk(30, false)], 10_000);
        assert_eq!(d.update(&[mk(40, false)], 15_000), Some((true, true)));
    }

    #[test]
    fn delivery_failures_become_enum_only_events() {
        let (k, d) = delivery_to_beta("message_decrypt", "stored a placeholder: [E2EE:NO_KEY] for pat@example.com").unwrap();
        assert_eq!(k, "key_decrypt_failed");
        assert_eq!(d["code"], "NO_KEY");
        assert_eq!(d["scope"], "dm");
        let (k, d) = delivery_to_beta("message_send", "send failed: server answered status 403 forbidden to pat@example.com").unwrap();
        assert_eq!((k, d["stage"].as_str(), d["code"].as_str()), ("msg_send_failed", Some("send"), Some("HTTP_403")));
        assert!(delivery_to_beta("message_send_retry", "send will retry: x").is_none());
        assert_eq!(delivery_to_beta("other", "pull failed: offline").unwrap().0, "msg_fetch_gap");
        // nothing the person wrote can ride along
        for (k, m) in [("message_send", "send failed: hello pat@example.com 3f9a12bc-1111-2222-3333-444455556666")] {
            let (_, d) = delivery_to_beta(k, m).unwrap();
            let all = Value::Object(d).to_string();
            assert!(!all.contains("pat") && !all.contains("3f9a12bc") && !all.contains("hello"), "{all}");
        }
    }

    #[test]
    fn app_version_and_platform_strings() {
        for ok in ["0.2.0", "1.0.24-staging.223", "0.1.0+build5", "12.345.678901"] { assert!(valid_app_version(ok), "{ok}"); }
        for bad in ["", "v1.0.0", "1.0", "1.0.0 ", "1.0.0-", &format!("1.0.0-{}", "a".repeat(65))] { assert!(!valid_app_version(bad), "{bad}"); }
        let mut r = Reporter::new("s".into());
        r.configure("garbage", "windows");
        assert_eq!((r.app_version.as_str(), r.platform.as_str()), ("0.0.0", "android"), "an invalid value never replaces the default");
        r.configure("0.3.1", "ios");
        assert_eq!((r.app_version.as_str(), r.platform.as_str()), ("0.3.1", "ios"));
    }

    // ── engine level: what actually goes over the wire ─────────────────────────────────────────

    #[derive(Default)]
    struct Hits { posts: Mutex<Vec<(String, Value, bool)>> }

    async fn serve(h: std::sync::Arc<Hits>, status: u16) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = l.accept().await else { break };
                let h = h.clone();
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = vec![0u8; 65536];
                    let (head, body) = loop {
                        let n = sock.read(&mut tmp).await.unwrap_or(0);
                        if n == 0 { return; }
                        buf.extend_from_slice(&tmp[..n]);
                        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&buf[..p]).to_string();
                            let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").and_then(|v| v.trim().parse::<usize>().ok())).unwrap_or(0);
                            if buf.len() >= p + 4 + len { break (head, buf[p + 4..p + 4 + len].to_vec()); }
                        }
                    };
                    let path = head.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_owned();
                    let dev = head.to_ascii_lowercase().contains("x-device-id: my-dev");
                    h.posts.lock().unwrap().push((path, serde_json::from_slice(&body).unwrap_or_default(), dev));
                    let _ = sock.write_all(format!("HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
                });
            }
        });
        port
    }

    fn engine_on(port: u16) -> std::sync::Arc<Engine> {
        use crate::engine::EngineConfig;
        let e = Engine::open(EngineConfig {
            db_path: None, db_key: [7; 32],
            api: cl_net::ApiConfig { base_url: format!("http://127.0.0.1:{port}/v1"), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "t".into(), media_dir: None,
        }).unwrap();
        e.ensure_identity().unwrap();
        e.persist_session("me", cl_net::TokenPair { access: "a".into(), refresh: "r".into() }).unwrap();
        e.api.set_device_id(Some("my-dev".into()));
        e
    }

    /// One test owns the process-wide reporter (the statics), so the gates are walked in order.
    #[tokio::test]
    async fn toggle_off_sends_nothing_and_offers_no_rating_card_toggle_on_rates_with_the_summary() {
        let hits = std::sync::Arc::new(Hits::default());
        let e = engine_on(serve(hits.clone(), 204).await);
        let beta_posts = |h: &Hits| h.posts.lock().unwrap().iter().filter(|p| p.0.starts_with("/v1/diagnostics/beta/")).cloned().collect::<Vec<_>>();

        // server switch ON, signed in, local toggle OFF (the default).
        e.beta_start("0.2.0", "android");
        set_server_enabled(true);
        assert!(!e.beta_enabled(), "opt-in: off until the person says yes");
        report("msg_send_failed", None, None);
        send_profile(build_profile(&ProfileInput::default()));
        call_begin("dm", true, 1_000);
        call_sample(&sample(40.0, 0.5), 6_000);
        e.beta_debug_arm_rating();
        let end = e.beta_call_end(61_000);
        assert!(!end.show_card && !end.held, "toggle off: NO rating card, even when the cadence is due");
        e.beta_flush().await;
        assert!(beta_posts(&hits).is_empty(), "toggle off: NO automatic upload of any kind, got {:?}", beta_posts(&hits));

        // nothing to rate, nothing to send: a rating attempt is refused and NOTHING (not even a rating-only body) is posted.
        assert!(!e.beta_submit_rating(4, vec![]).await);
        e.beta_dismiss_card();
        // a second due call is still not offered (and the cadence did not move, so it is still due once the toggle is on).
        call_begin("group", true, 1_000_000);
        call_sample(&sample(50.0, 1.0), 1_005_000);
        assert!(!e.beta_call_end(1_070_000).show_card);
        assert!(!e.beta_submit_rating(2, vec!["echo".into()]).await);
        e.beta_flush().await;
        assert!(beta_posts(&hits).is_empty(), "toggle off: no rating-only body, nothing at all: {:?}", beta_posts(&hits));

        // sharing ON: events + summary flow automatically, in the contract's shapes.
        e.set_beta_enabled(true);
        assert!(is_active());
        report("msg_send_failed", Some(&obj(json!({"stage": "send", "code": "HTTP_500"}))), None);
        call_begin("channel", true, 200_000);
        call_sample(&sample(30.0, 0.0), 205_000);
        e.beta_debug_arm_rating();
        let end = e.beta_call_end(260_000);
        assert!(end.show_card && !end.held, "toggle on: the card is offered per the cadence");
        assert!(e.beta_submit_rating(2, vec!["echo".into(), "bogus".into()]).await);
        e.beta_flush().await;
        let all = beta_posts(&hits);
        let routes: Vec<_> = all.iter().map(|p| p.0.clone()).collect();
        assert!(routes.contains(&"/v1/diagnostics/beta/events".into()) && routes.contains(&"/v1/diagnostics/beta/call-summary".into()), "{routes:?}");
        let sum = all.iter().find(|p| p.0 == "/v1/diagnostics/beta/call-summary").unwrap();
        assert!(sum.2, "x-device-id rides along");
        assert_eq!((sum.1["rating"].as_i64(), sum.1["rating_tags"].clone(), sum.1["call_type"].as_str()), (Some(2), json!(["echo"]), Some("channel")), "the rating rides WITH its summary");
        assert!(all.iter().all(|p| p.1.get("call_type").is_some() || p.0.ends_with("/events") || p.0.ends_with("/profile")), "no rating-only body is ever posted: {all:?}");

        // turning it off again drops what is queued and stops everything.
        let before = beta_posts(&hits).len();
        report("ws_churn", None, None);
        e.set_beta_enabled(false);
        e.beta_flush().await;
        assert_eq!(beta_posts(&hits).len(), before, "off again: nothing more leaves");

        // signed out: nothing, even with everything else on.
        e.set_beta_enabled(true);
        e.beta_stop();
        report("app_freeze", None, None);
        e.beta_flush().await;
        assert_eq!(beta_posts(&hits).len(), before);
        set_server_enabled(false);
    }

    #[tokio::test]
    async fn an_api_that_does_not_know_the_platform_is_dropped_quietly_and_never_stormed() {
        // A private Reporter + the same classify/complete the engine uses, against a server that answers 400.
        let hits = std::sync::Arc::new(Hits::default());
        let port = serve(hits.clone(), 400).await;
        let e = engine_on(port);
        let mut r = active_reporter();
        for i in 0..6 {
            r.report("app_freeze", Some(&obj(json!({"phase": format!("p{i}")}))), None, 1_000 + i);
            while let Some(job) = r.next_job(2_000) {
                let res: std::result::Result<Value, _> = e.api.request(cl_net::reqwest::Method::POST, &format!("/diagnostics/beta/{}", job.route), Some(&job.body), true).await;
                let out = match &res { Ok(_) => Outcome::Ok, Err(x) => classify(x.status()) };
                if !r.complete(job.token, out) { break; }
            }
        }
        assert!(r.paused(), "two refusals pause the reporter");
        assert_eq!(hits.posts.lock().unwrap().len(), 2, "exactly two requests, then silence for the rest of the session");
    }
}
