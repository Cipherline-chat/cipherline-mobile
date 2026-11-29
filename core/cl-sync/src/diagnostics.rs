//! Settings → Advanced → Help & feedback / Troubleshooting logs (desktop `utils/diagnostics/*`,
//! `utils/deliveryDiagnostics.ts`, `ReportProblemModal`).
//!
//! Privacy contract (desktop's, kept): a report never carries message content, keys, tokens,
//! names, e-mail addresses (except the optional reply address the person typed, kept OUTSIDE the
//! payload), conversation/server/channel names or other people's ids. Everything free-form passes
//! `scrub_text`, and the server re-scrubs. The body is built once and the SAME text is shown in
//! the preview, saved/shared and uploaded.
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

use regex::Regex;
use serde_json::{json, Map, Value};

use crate::engine::Engine;
use crate::Result;

// ── scrubbing ──────────────────────────────────────────────────────────────────────────

fn rx(cell: &'static OnceLock<Vec<(Regex, &'static str)>>) -> &'static [(Regex, &'static str)] {
    cell.get_or_init(|| {
        [
            (r"eyJ[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]{5,}\.[A-Za-z0-9_-]*", "<token>"),
            (r"<@[^>]{0,200}>", "<mention>"),
            (r"<:[^>]{0,200}>", "<emoji>"),
            (r"[A-Za-z][A-Za-z0-9+.-]{1,12}://[^\s\x22'<>)\]]+", "<url>"),
            (r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}", "<email>"),
            (r"[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}", "<id>"),
            (r"\b(?:[0-9a-fA-F]{1,4}:){3,7}[0-9a-fA-F]{1,4}\b", "<ip>"),
            (r"\b[0-9]{1,3}(?:\.[0-9]{1,3}){3}\b", "<ip>"),
            (r"/(?:data|storage|sdcard|mnt|private|var|Users|home)/[^\s:,;)]+", "<path>"),
            (r"[A-Za-z0-9+/=_-]{24,}", "<blob>"),
        ].into_iter().map(|(p, r)| (Regex::new(p).expect("scrub pattern"), r)).collect()
    })
}

static SCRUBBERS: OnceLock<Vec<(Regex, &'static str)>> = OnceLock::new();

/// Redact anything that could identify a person, a chat or a credential in free text.
pub fn scrub_text(s: &str) -> String {
    let mut out = s.to_owned();
    for (re, with) in rx(&SCRUBBERS) {
        out = re.replace_all(&out, *with).into_owned();
    }
    out
}

/// A code-identifier stack frame (`pkg.Class.method(File.kt:12)`): nothing personal in it, and the
/// blob rule would mangle long Kotlin names, so frames of exactly this shape stay verbatim.
fn is_code_frame(s: &str) -> bool {
    static FRAME: OnceLock<Regex> = OnceLock::new();
    FRAME.get_or_init(|| Regex::new(r"^[A-Za-z0-9_.$<>-]{1,160}\([A-Za-z0-9_.$-]{1,80}(?::[0-9]{1,6})?\)$").unwrap()).is_match(s)
}

pub fn scrub_stack(frames: &[String]) -> Vec<String> {
    frames.iter().take(12).map(|f| { let f = f.trim(); if is_code_frame(f) { f.to_owned() } else { "<frame>".to_owned() } }).collect()
}

// ── delivery log ───────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct DeliveryEntry {
    /// When the FIRST of this line's occurrences happened.
    pub at_ms: i64,
    pub kind: String,
    pub code: String,
    pub message: String,
    /// How many times this exact line happened back to back (see [`DELIVERY_COLLAPSE_MS`]); 1 = once.
    pub count: u32,
    /// When the LAST of them happened.
    pub last_ms: i64,
}

/// An identical line (same kind, same scrubbed text) within this long of the last identical one is the SAME row with a count, not a
/// new one: 154 near-identical `UNANSWERED` lines pushed everything else out of the 200-row buffer in one owner log (2026-11-25).
pub const DELIVERY_COLLAPSE_MS: i64 = 60_000;
/// How far back a repeated line looks for its twin (two alternating lines still collapse).
const COLLAPSE_LOOKBACK: usize = 12;

const MAX_ENTRIES: usize = 200;
static LOG: OnceLock<Mutex<VecDeque<DeliveryEntry>>> = OnceLock::new();
fn log() -> &'static Mutex<VecDeque<DeliveryEntry>> { LOG.get_or_init(|| Mutex::new(VecDeque::new())) }

/// `HTTP_403` / `E2EE_X` style code from an error text, else `UNKNOWN`.
pub fn code_of(message: &str) -> String {
    static HTTP: OnceLock<Regex> = OnceLock::new();
    static E2EE: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = E2EE.get_or_init(|| Regex::new(r"\[E2EE:([A-Z_]+)\]").unwrap()).captures(message) { return c[1].to_owned(); }
    if let Some(c) = HTTP.get_or_init(|| Regex::new(r"(?i)(?:status|http)[ _:=]*([45][0-9]{2})\b|\b([45][0-9]{2})\b").unwrap()).captures(message) {
        let n = c.get(1).or_else(|| c.get(2)).map(|m| m.as_str()).unwrap_or("");
        return format!("HTTP_{n}");
    }
    "UNKNOWN".to_owned()
}

/// Record a delivery failure. In memory only, bounded, never persisted (desktop's rule).
pub fn record_delivery(kind: &str, message: &str) {
    crate::beta_diag::on_delivery(kind, message);
    record_delivery_at(kind, message, cl_net::api::now_ms());
}

pub fn record_delivery_at(kind: &str, message: &str, now_ms: i64) {
    let mut l = log().lock().unwrap_or_else(|e| e.into_inner());
    push_delivery(&mut l, kind, message, now_ms);
}

/// The collapse + bounded push, on an already-locked log (tests hold the lock across a burst so parallel tests' lines cannot land in between).
fn push_delivery(l: &mut VecDeque<DeliveryEntry>, kind: &str, message: &str, now_ms: i64) {
    let msg: String = scrub_text(message).chars().take(300).collect();
    if let Some(e) = l.iter_mut().rev().take(COLLAPSE_LOOKBACK).find(|e| e.kind == kind && e.message == msg && now_ms - e.last_ms < DELIVERY_COLLAPSE_MS) {
        e.count = e.count.saturating_add(1);
        e.last_ms = now_ms;
        return;
    }
    l.push_back(DeliveryEntry { at_ms: now_ms, kind: kind.to_owned(), code: code_of(message), message: msg, count: 1, last_ms: now_ms });
    while l.len() > MAX_ENTRIES { l.pop_front(); }
}

/// calls-4: a `Diagnostic` that is a plain NOTE, not a failure. "Dial skipped: the OS reports no usable network for this app" is the
/// battery round's intended behaviour (a backgrounded gateway does not redial into a network the OS has marked unusable); it used to be
/// logged as an error on every skipped dial and filled `recent_errors`, burying the real ones (owner reports: 20 of 20 rows).
pub fn is_note(diag: &str) -> bool { diag.starts_with("Dial skipped:") }

/// Classify an engine `Diagnostic` string into a delivery kind.
pub fn kind_of(diag: &str) -> &'static str {
    if diag.starts_with("send will retry") { "message_send_retry" }
    else if diag.starts_with("send failed") { "message_send" }
    else if diag.starts_with("outbox") { "message_persist" }
    else if diag.starts_with("conn:") { "connection" }
    else if diag.contains("decrypt") { "message_decrypt" }
    else { "other" }
}

// ── notes (not failures) ────────────────────────────────────────────────────────────────

/// A line of the report that is information, not an error: "served N epoch(s) of a channel to a member device",
/// "refused: requester cannot view the channel". These used to go through `record_delivery`, which made the report
/// list them as `recent_errors` of kind "error" (owner report 2026-11: 20 of 20 rows). Identical lines within
/// `NOTE_COLLAPSE_MS` collapse into one row with a count, so a busy key holder cannot flood the list.
#[derive(Clone, Debug, PartialEq)]
pub struct NoteEntry { pub at_ms: i64, pub kind: String, pub message: String, pub count: u32 }

pub const NOTE_COLLAPSE_MS: i64 = 60_000;
const MAX_NOTES: usize = 60;
static NOTES: OnceLock<Mutex<VecDeque<NoteEntry>>> = OnceLock::new();
fn notes() -> &'static Mutex<VecDeque<NoteEntry>> { NOTES.get_or_init(|| Mutex::new(VecDeque::new())) }

pub fn record_note(kind: &str, message: &str) { record_note_at(kind, message, cl_net::api::now_ms()) }

pub fn record_note_at(kind: &str, message: &str, now_ms: i64) {
    let msg: String = scrub_text(message).chars().take(200).collect();
    let mut l = notes().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(e) = l.iter_mut().rev().find(|e| e.kind == kind && e.message == msg && now_ms - e.at_ms < NOTE_COLLAPSE_MS) {
        e.count = e.count.saturating_add(1);
        return;
    }
    l.push_back(NoteEntry { at_ms: now_ms, kind: kind.to_owned(), message: msg, count: 1 });
    while l.len() > MAX_NOTES { l.pop_front(); }
}

/// Newest first.
pub fn note_entries() -> Vec<NoteEntry> { notes().lock().unwrap_or_else(|e| e.into_inner()).iter().rev().cloned().collect() }
pub fn clear_notes() { notes().lock().unwrap_or_else(|e| e.into_inner()).clear() }

pub fn delivery_entries() -> Vec<DeliveryEntry> { log().lock().unwrap().iter().rev().cloned().collect() }

/// ` (x17 in 7 s)` for a collapsed row, nothing for a single one.
pub fn repeat_suffix(e: &DeliveryEntry) -> String {
    if e.count <= 1 { return String::new(); }
    let secs = ((e.last_ms - e.at_ms).max(0) + 500) / 1000;
    format!(" (x{} in {} s)", e.count, secs)
}

pub fn clear_delivery() { log().lock().unwrap().clear() }

/// (`kind:code`, count), biggest first.
pub fn delivery_counts() -> Vec<(String, u32)> { counts_of(log().lock().unwrap().iter()) }

fn counts_of<'a>(entries: impl Iterator<Item = &'a DeliveryEntry>) -> Vec<(String, u32)> {
    let mut m: std::collections::BTreeMap<String, u32> = Default::default();
    for e in entries { *m.entry(format!("{}:{}", e.kind, e.code)).or_default() += e.count; }
    let mut v: Vec<_> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    v
}

/// Desktop `formatReport` for the copy button.
pub fn delivery_report_text() -> String { report_text_of(&delivery_entries()) }

/// The report for these rows (newest first), from one snapshot.
fn report_text_of(entries: &[DeliveryEntry]) -> String {
    if entries.is_empty() { return "No delivery failures recorded this session.".into(); }
    let by_type = counts_of(entries.iter()).iter().map(|(k, n)| format!("  {k}: {n}")).collect::<Vec<_>>().join("\n");
    let lines = entries.iter().map(|e| format!("{} [{}] {} — {}{}", cl_crypto::time::to_iso(e.at_ms), e.kind, e.code, e.message, repeat_suffix(e))).collect::<Vec<_>>().join("\n");
    let total: u32 = entries.iter().map(|e| e.count).sum();
    format!("Delivery diagnostics — {total} entries this session\n\nBy type:\n{by_type}\n\nDetail (newest first):\n{lines}")
}

// ── crash auto-send policy (desktop `autoSend.ts`) ─────────────────────────────────────

pub const AUTO_SEND_DAILY_CAP: usize = 3;
pub const AUTO_SEND_WINDOW_MS: i64 = 24 * 3_600_000;
pub const AUTO_SEND_DEDUPE_MS: i64 = 7 * 24 * 3_600_000;
const MAX_SEND_LOG: usize = 50;

/// FNV-1a 32-bit, hex: enough to dedupe, reveals nothing about the text.
pub fn signature_hash(sig: &str) -> String {
    let mut h: u32 = 0x811c9dc5;
    for u in sig.encode_utf16() { h ^= u as u32; h = h.wrapping_mul(0x01000193); }
    format!("{h:08x}")
}

/// May this crash be sent automatically now? Only with the toggle on (default OFF), at most
/// `AUTO_SEND_DAILY_CAP` in any rolling 24 h, and one send per signature per 7 days.
pub fn may_auto_send(enabled: bool, signature: &str, log: &[(String, i64)], now: i64) -> bool {
    if !enabled { return false; }
    let recent = log.iter().filter(|(_, at)| now - at < AUTO_SEND_WINDOW_MS && *at <= now).count();
    if recent >= AUTO_SEND_DAILY_CAP { return false; }
    let h = signature_hash(signature);
    !log.iter().any(|(lh, at)| *lh == h && now - at < AUTO_SEND_DEDUPE_MS)
}

/// A Rust panic as the pending-crash note both phones keep on disk (the same JSON shape Android writes:
/// `error_name`, `message`, `stack`, `occurred_at`). Only the source file's base name and line are kept as the
/// code location; the message is cut to 300 characters here and scrubbed again when a report is built.
pub fn panic_note_json(file: Option<&str>, line: u32, payload: &str, now_ms: i64) -> String {
    let base: String = file.and_then(|f| f.rsplit(['/', '\\']).next()).unwrap_or("unknown")
        .chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '_' || c == '-' { c } else { '_' }).take(60).collect();
    json!({
        "error_name": "RustPanic",
        "message": payload.chars().take(300).collect::<String>(),
        "stack": [format!("rust.{base}({base}:{line})")],
        "occurred_at": cl_crypto::time::to_iso(now_ms),
    }).to_string()
}

// ── the report ─────────────────────────────────────────────────────────────────────────

pub const CATEGORIES: [(&str, &str, &str); 7] = [
    ("screen_share", "Screen share quality", "Choppy, blurry, or not reaching the frame rate you picked"),
    ("call_audio", "Call or audio quality", "Robotic or cutting-out voices, echo, people can’t hear you"),
    ("video_camera", "Video or camera", "Camera won’t start, freezes, looks dark or stutters"),
    ("performance", "Performance or freezes", "Slow, stuttering, or “Not responding” moments"),
    ("crash", "Crash", "Cipherline closed, went blank, or showed an error screen"),
    ("notifications", "Notifications", "Missing, late or unwanted notifications and sounds"),
    ("other", "Something else", "Anything that doesn’t fit the categories above"),
];

pub const MAX_DESCRIPTION: usize = 4000;

#[derive(Clone, Debug, Default)]
pub struct CrashInput {
    /// Exception class (simple name).
    pub error_name: String,
    pub message: String,
    pub stack: Vec<String>,
    /// ISO instant.
    pub occurred_at: String,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceInfo {
    /// `android` | `ios`.
    pub platform: String,
    /// Already shaped like `14(sdk34)`.
    pub os_version: String,
    pub app_version: String,
    pub build_commit: String,
    /// `stable` | `dev`.
    pub channel: String,
    pub arch: String,
    pub cpu_cores: u32,
    pub ram_gb: f32,
}

/// One Performance log row (desktop `PerfRow`): seconds before the report (<= 0), how long the
/// stall was, and a fixed activity word. Never anything the person did or saw.
#[derive(Clone, Debug, Default)]
pub struct PerfRowInput {
    pub t_s: f64,
    pub ms: u32,
    pub activity: String,
}

pub const MAX_PERF_ROWS: usize = 300;

#[derive(Clone, Debug, Default)]
pub struct ReportInput {
    /// App stalls recorded this session (newest last), for the performance category.
    pub perf: Vec<PerfRowInput>,
    pub category: String,
    pub description: String,
    pub reply_email: String,
    /// `manual` | `crash_prompt` | `auto_crash`.
    pub trigger: String,
    pub device: DeviceInfo,
    pub crash: Option<CrashInput>,
}

/// Desktop `isValidReplyEmail` (the API's `@IsEmail` is stricter; this keeps obvious typos out).
pub fn valid_reply_email(e: &str) -> bool {
    let e = e.trim();
    if e.len() > 254 { return false; }
    let Some((local, domain)) = e.split_once('@') else { return false };
    !local.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.') && !e.contains(char::is_whitespace) && domain.matches('@').count() == 0
}

/// The settings that help with a report: switches and choices only, never text the person typed
/// (a keyword list is private words, so only its count goes in).
fn settings_snapshot(e: &Engine, category: &str) -> Map<String, Value> {
    let mut m = Map::new();
    let flag = |k: &str, def: bool| Value::Bool(e.setting(k).map(|v| v == "true").unwrap_or(def));
    let text = |k: &str, def: &str| Value::String(e.setting(k).unwrap_or_else(|| def.to_owned()));
    if category == "notifications" || category == "other" || category == "crash" {
        for (k, d) in [("notif.enabled", true), ("notif.sounds_enabled", true), ("notif.quick_reply_enabled", true), ("notif.suppress_when_app_open", true),
            ("notif.suppress_when_active_conv", true), ("notif.dnd_manual", false), ("notif.dnd_schedule_enabled", false), ("notif.dnd_when_in_call", false),
            ("notif.dnd_when_status_away", false), ("notif.dnd_let_mentions_through", false), ("notif.show_badge_count", true)] {
            m.insert(k.to_owned(), flag(k, d));
        }
        m.insert("notif.show_preview".into(), text("notif.show_preview", "full"));
        m.insert("notif.lock_screen".into(), text("notif.lock_screen", "show"));
        m.insert("notif.keywords_count".into(), json!(e.notif_keywords().len()));
    }
    m.insert("retention.dm_messages".into(), Value::String(e.retention_default("dm", false)));
    m.insert("retention.server_messages".into(), Value::String(e.retention_default("server", false)));
    m
}

/// Build the report body (schema 1). The returned JSON is exactly what is previewed and sent.
pub fn build_report(e: &Engine, i: &ReportInput) -> Result<String> {
    let category = CATEGORIES.iter().find(|c| c.0 == i.category).map(|c| c.0).unwrap_or("other");
    let d = &i.device;
    let now = cl_crypto::time::to_iso(cl_net::api::now_ms());
    let mut payload = json!({
        "generated_at": now,
        "trigger": match i.trigger.as_str() { "crash_prompt" | "auto_crash" | "manual" | "in_call" => i.trigger.as_str(), _ => "manual" },
        "system": {
            "app_version": d.app_version,
            "build_commit": if d.build_commit.is_empty() { "unknown" } else { d.build_commit.as_str() },
            "channel": d.channel,
            "platform": d.platform,
            "os_version": d.os_version,
            "arch": d.arch,
            "cpu_cores": d.cpu_cores,
            "ram_gb": (f64::from(d.ram_gb) * 10.0).round() / 10.0,
        },
        "settings": Value::Object(settings_snapshot(e, category)),
    });
    // Recent delivery failures: kind, code and a scrubbed one-line message. Newest first, at most 20.
    let errors: Vec<Value> = delivery_entries().into_iter().take(20).map(|x| {
        json!({ "t_s": ((x.at_ms - cl_net::api::now_ms()) as f64 / 100.0).round() / 10.0, "kind": "error", "name": x.kind, "message": format!("{} {}{}", x.code, x.message, repeat_suffix(&x)), "count": x.count })
    }).collect();
    if !errors.is_empty() { payload["recent_errors"] = Value::Array(errors); }
    // Informational lines (key serving, ...): kept apart so they never read as failures. Newest first, at most 20.
    let notes: Vec<Value> = note_entries().into_iter().take(20).map(|x| {
        json!({ "t_s": ((x.at_ms - cl_net::api::now_ms()) as f64 / 100.0).round() / 10.0, "kind": "note", "name": x.kind, "message": x.message, "count": x.count })
    }).collect();
    if !notes.is_empty() { payload["recent_notes"] = Value::Array(notes); }
    // Key state: undecryptable envelopes by reason, send protection, channels whose latest key is not held (counts and opaque ids).
    payload["key_diagnostics"] = Value::Array(e.key_diagnostics_scrubbed().into_iter().map(Value::String).collect());
    // The call's own numbers and decision log (desktop `payload.webrtc` / `payload.call_events`): memory-only,
    // placeholders for tracks, never an id or a name. Only for the categories a call problem files under.
    if matches!(category, "call_audio" | "screen_share" | "video_camera" | "performance" | "other") {
        if let Some((webrtc, events)) = crate::beta_diag::report_extras(cl_net::api::now_ms()) {
            payload["webrtc"] = webrtc;
            if events.as_array().is_some_and(|a| !a.is_empty()) { payload["call_events"] = events; }
        }
    }
    if !i.perf.is_empty() {
        let total = i.perf.len();
        let rows: Vec<Value> = i.perf.iter().rev().take(MAX_PERF_ROWS).rev().map(|r| {
            json!({ "t_s": (r.t_s.min(0.0) * 10.0).round() / 10.0, "source": "renderer", "ms": r.ms, "activity": scrub_text(&r.activity).chars().take(40).collect::<String>() })
        }).collect();
        payload["perf_log"] = json!({ "rows": rows, "total_rows": total });
    }
    if let Some(c) = &i.crash {
        let mut crash = json!({
            "kind": "main_exception",
            "error_name": scrub_text(&c.error_name).chars().take(80).collect::<String>(),
            "message": scrub_text(&c.message).chars().take(300).collect::<String>(),
            "occurred_at": c.occurred_at,
            "app_version_at_crash": d.app_version,
        });
        let frames = scrub_stack(&c.stack);
        if !frames.is_empty() { crash["stack"] = Value::String(frames.join("\n")); }
        payload["crash"] = crash;
    }
    let mut body = json!({
        "schema": 1,
        "category": category,
        "app_version": d.app_version,
        "platform": d.platform,
        "os_version": d.os_version,
        "payload": payload,
    });
    let desc = scrub_text(i.description.trim());
    if !desc.is_empty() { body["description"] = Value::String(desc.chars().take(MAX_DESCRIPTION).collect()); }
    // Typed by the person for support to answer: not scrubbed, not in the payload.
    if valid_reply_email(&i.reply_email) { body["reply_email"] = Value::String(i.reply_email.trim().to_owned()); }
    serde_json::to_string_pretty(&body).map_err(|x| crate::SyncError::State(x.to_string()))
}

/// Why an upload failed, in desktop's words (`FAILURE_COPY`).
pub fn failure_copy(reason: &str) -> &'static str {
    match reason {
        "too_large" => "This report is larger than the server accepts. Share it as a file instead and attach it when you contact support.",
        "rate_limited" => "You’ve sent several reports recently — try again later, or share it as a file.",
        "offline" => "You’re offline, so the report couldn’t be sent. Try again when you’re back online, or share it as a file.",
        "unauthorized" => "Your session has expired. Sign in again to send it, or share it as a file.",
        "rejected" => "The server didn’t accept this report. Share it as a file and send it to support instead.",
        _ => "Something went wrong on our side. Try again in a moment, or share it as a file.",
    }
}

/// `3f9a12bc-…` -> `3F9A-12BC`.
pub fn short_reference(id: &str) -> Option<String> {
    let hex: String = id.chars().filter(|c| c.is_ascii_hexdigit()).take(8).collect::<String>().to_uppercase();
    (hex.len() == 8).then(|| format!("{}-{}", &hex[..4], &hex[4..]))
}

impl Engine {
    pub fn auto_send_enabled(&self) -> bool { self.setting("diag.auto_send").is_some_and(|v| v == "true") }
    pub fn set_auto_send_enabled(&self, on: bool) { let _ = self.set_setting("diag.auto_send", Some(if on { "true" } else { "false" })); }

    fn send_log(&self) -> Vec<(String, i64)> {
        self.setting("diag.auto_send_log").and_then(|r| serde_json::from_str::<Vec<(String, i64)>>(&r).ok()).unwrap_or_default()
    }

    /// Crash signature: exception class + top code frame (never the message).
    pub fn crash_signature(c: &CrashInput) -> String { format!("{}|{}", c.error_name, c.stack.first().map(String::as_str).unwrap_or("")) }

    pub fn may_auto_send_crash(&self, c: &CrashInput) -> bool {
        may_auto_send(self.auto_send_enabled(), &Self::crash_signature(c), &self.send_log(), cl_net::api::now_ms())
    }

    pub fn note_crash_sent(&self, c: &CrashInput) {
        let now = cl_net::api::now_ms();
        let mut l: Vec<_> = self.send_log().into_iter().filter(|(_, at)| now - at < AUTO_SEND_DEDUPE_MS).collect();
        l.push((signature_hash(&Self::crash_signature(c)), now));
        let skip = l.len().saturating_sub(MAX_SEND_LOG);
        let l: Vec<_> = l.into_iter().skip(skip).collect();
        let _ = self.set_setting("diag.auto_send_log", Some(&serde_json::to_string(&l).unwrap_or_default()));
    }

    /// `POST /diagnostics/reports` with the exact body text. `Ok(id)` or an `Err` whose text is
    /// one of the failure reasons (`offline`, `rate_limited`, ...).
    pub async fn send_report(&self, body: &str) -> std::result::Result<Option<String>, String> {
        let v: Value = serde_json::from_str(body).map_err(|_| "rejected".to_owned())?;
        let res: std::result::Result<Value, _> = self.api.request(cl_net::reqwest::Method::POST, "/diagnostics/reports", Some(&v), true).await;
        match res {
            Ok(r) => Ok(r.get("id").and_then(Value::as_str).map(str::to_owned)),
            Err(e) => Err(match e.status() {
                Some(413) => "too_large", Some(429) => "rate_limited", Some(401 | 403) => "unauthorized",
                Some(s) if (400..500).contains(&s) => "rejected", Some(_) => "server", None => "offline",
            }.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrub_removes_what_identifies_people_and_credentials() {
        let s = scrub_text("mail me at pat@example.com or see https://x.test/a?t=1, ip 192.168.1.20, id 3f9a12bc-1111-2222-3333-444455556666, <@u:3f9a12bc-1111-2222-3333-444455556666:Pat> tok eyJhbGciOi.eyJ1c2VyX2lk.abcDEF-_ blob QWxhZGRpbjpvcGVuIHNlc2FtZQ12345678 at /data/user/0/chat.cipherline.app/files/core.db ok");
        for bad in ["pat@example.com", "https://", "192.168", "3f9a12bc", "Pat", "eyJ", "QWxhZGRpbjpvcGVuIHNlc2FtZQ", "/data/user"] {
            assert!(!s.contains(bad), "{bad} leaked: {s}");
        }
        assert!(s.contains("<email>") && s.contains("<url>") && s.contains("<ip>") && s.contains("<id>") && s.contains("<mention>") && s.contains("<token>") && s.contains("<path>"));
        assert!(s.ends_with("ok"));
        assert_eq!(scrub_text("plain words stay"), "plain words stay");
    }

    #[test]
    fn a_panic_note_has_the_android_shape_and_survives_the_stack_scrubber() {
        let j: Value = serde_json::from_str(&panic_note_json(Some("core/cl-sync/src/engine.rs"), 812, &"x".repeat(500), 1_700_000_000_000)).unwrap();
        assert_eq!(j["error_name"], "RustPanic");
        assert_eq!(j["message"].as_str().unwrap().len(), 300);
        assert_eq!(j["occurred_at"], "2023-11-14T22:13:20.000Z");
        let frames: Vec<String> = j["stack"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_owned()).collect();
        assert_eq!(frames, vec!["rust.engine.rs(engine.rs:812)".to_owned()]);
        assert_eq!(scrub_stack(&frames), frames, "a code frame stays verbatim");
        let odd: Value = serde_json::from_str(&panic_note_json(Some("C:\\Users\\Pat Smith\\x y.rs"), 1, "m", 0)).unwrap();
        let f = odd["stack"][0].as_str().unwrap().to_owned();
        assert_eq!(scrub_stack(&[f.clone()])[0], f);
        assert!(!f.contains("Pat"));
        assert_eq!(serde_json::from_str::<Value>(&panic_note_json(None, 0, "m", 0)).unwrap()["stack"][0], "rust.unknown(unknown:0)");
    }

    #[test]
    fn stack_frames_keep_code_names_only() {
        let f = scrub_stack(&["chat.cipherline.nativeapp.ui.NotificationSettingsKt.NotificationsPaneBlock(NotificationSettings.kt:120)".into(), "Pat said hi to pat@example.com".into()]);
        assert!(f[0].starts_with("chat.cipherline.nativeapp.ui.NotificationSettingsKt"));
        assert_eq!(f[1], "<frame>");
        assert_eq!(scrub_stack(&(0..30).map(|i| format!("a.B.c{i}(F.kt:{i})")).collect::<Vec<_>>()).len(), 12);
    }

    #[test]
    fn perf_rows_are_bounded_and_land_in_the_payload() {
        let e = engine_for_report();
        let perf: Vec<_> = (0..400).map(|i| PerfRowInput { t_s: -(i as f64), ms: 800 + i, activity: "ui_frame_stall".into() }).collect();
        let body = build_report(&e, &ReportInput { category: "performance".into(), perf, device: DeviceInfo { app_version: "0.2.0".into(), platform: "android".into(), os_version: "14(sdk34)".into(), ..Default::default() }, ..Default::default() }).unwrap();
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["payload"]["perf_log"]["rows"].as_array().unwrap().len(), MAX_PERF_ROWS);
        assert_eq!(v["payload"]["perf_log"]["total_rows"], 400);
        assert_eq!(v["platform"], "android");
        assert!(v["payload"]["settings"]["retention.dm_messages"].is_string());
        assert!(v.get("reply_email").is_none() && v.get("description").is_none());
        // a typed description and a valid reply address, the first scrubbed, the second not in the payload
        let body = build_report(&e, &ReportInput { category: "other".into(), description: "it broke for pat@example.com".into(), reply_email: "me@example.org".into(), ..Default::default() }).unwrap();
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["description"], "it broke for <email>");
        assert_eq!(v["reply_email"], "me@example.org");
        assert!(!v["payload"].to_string().contains("me@example.org"));
    }

    fn engine_for_report() -> std::sync::Arc<Engine> {
        use crate::engine::EngineConfig;
        Engine::open(EngineConfig {
            db_path: None, db_key: [5; 32],
            api: cl_net::ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
            device_name: "test".into(), media_dir: None,
        }).unwrap()
    }

    #[test]
    fn delivery_codes() {
        assert_eq!(code_of("send failed: server answered status 403 forbidden"), "HTTP_403");
        assert_eq!(code_of("[E2EE:NO_PREKEY] nothing"), "NO_PREKEY");
        assert_eq!(code_of("boom"), "UNKNOWN");
        assert_eq!(kind_of("send failed: x"), "message_send");
        assert_eq!(kind_of("send will retry: x"), "message_send_retry");
    }

    #[test]
    fn auto_send_policy_matches_desktop() {
        let now = 1_000_000_000_000i64;
        assert!(!may_auto_send(false, "a|b", &[], now), "default off");
        assert!(may_auto_send(true, "a|b", &[], now));
        let h = signature_hash("a|b");
        assert!(!may_auto_send(true, "a|b", &[(h.clone(), now - 3_600_000)], now), "same crash within a week is quiet");
        assert!(may_auto_send(true, "a|b", &[(h, now - AUTO_SEND_DEDUPE_MS - 1)], now));
        let three: Vec<_> = (0..3).map(|i| (format!("{i:08x}"), now - 1000 * (i + 1))).collect();
        assert!(!may_auto_send(true, "new|sig", &three, now), "daily cap of three");
        assert_eq!(signature_hash("hello"), "4f9f2cab");
        assert!(valid_reply_email("a@b.co") && !valid_reply_email("a@b") && !valid_reply_email("a b@c.de") && !valid_reply_email("@c.de"));
        assert_eq!(short_reference("3f9a12bc-0000").as_deref(), Some("3F9A-12BC"));
    }

    #[test]
    fn delivery_log_is_bounded_and_scrubbed() {
        clear_delivery();
        for i in 0..250 { record_delivery("message_send", &format!("failed {i} for pat@example.com")); }
        let e = delivery_entries();
        assert_eq!(e.len(), MAX_ENTRIES);
        assert!(!e[0].message.contains("pat@"), "scrubbed before it is stored");
        assert!(delivery_report_text().contains("By type:"));
        clear_delivery();
    }

    #[test]
    fn identical_delivery_lines_collapse_into_one_row_with_a_count_and_do_not_flood_the_buffer() {
        // The log is process-wide: other tests write to it in parallel, and some clear it (`clear_delivery`, `session_reset`). So the whole
        // test runs under ONE lock and asserts on a snapshot taken under it (int/wave11: in the full suite >11 foreign lines between two of
        // ours pushed the twin out of COLLAPSE_LOOKBACK -> a 7/5/5 split, and a parallel clear emptied the report; the test passed alone).
        let mut l = log().lock().unwrap_or_else(|e| e.into_inner());
        let snap = |l: &VecDeque<DeliveryEntry>| l.iter().rev().cloned().collect::<Vec<_>>();
        let mine = |all: &[DeliveryEntry]| all.iter().filter(|x| x.message.contains("zz-collapse")).cloned().collect::<Vec<_>>();
        // The owner's log: the same line 17 times in 7 s, a second line alternating with it, then one different failure.
        for i in 0..17 {
            push_delivery(&mut l, "other", "zz-collapse channel key c#1: kept on the server, will retry ([E2EE:UNANSWERED] viewers)", 10_000 + i * 400);
            push_delivery(&mut l, "other", "zz-collapse key request failed: no answer", 10_000 + i * 400 + 1);
        }
        push_delivery(&mut l, "message_send", "zz-collapse send failed", 17_000);
        let all = snap(&l);
        let e = mine(&all);
        assert_eq!(e.len(), 3, "35 lines are three rows: {e:?}");
        assert_eq!(e[0].kind, "message_send");
        let viewers = e.iter().find(|x| x.message.contains("viewers")).unwrap();
        assert_eq!((viewers.count, viewers.at_ms, viewers.last_ms), (17, 10_000, 10_000 + 16 * 400));
        assert_eq!(repeat_suffix(viewers), " (x17 in 6 s)");
        assert_eq!(repeat_suffix(&e[0]), "");
        assert!(report_text_of(&all).contains("(x17 in 6 s)"));
        let counts = counts_of(all.iter());
        assert!(counts.iter().any(|(k, n)| k == "other:UNANSWERED" && *n >= 17), "{counts:?}");
        // After the window the same line is a NEW row (a different episode).
        push_delivery(&mut l, "other", "zz-collapse key request failed: no answer", 10_000 + 17 * 400 + DELIVERY_COLLAPSE_MS + 5_000);
        assert_eq!(mine(&snap(&l)).len(), 4);
    }

    #[test]
    fn notes_are_not_errors_and_identical_ones_collapse() {
        clear_notes();
        for i in 0..50 { record_note_at("key_serve", "refused: requester cannot view the channel", 1_000 + i * 100); }
        record_note_at("key_serve", "served 3 epoch(s) of a channel to a member device", 2_000);
        let n = note_entries();
        assert_eq!(n.len(), 2, "50 identical lines are one row");
        assert_eq!(n[1].count, 50);
        assert_eq!(n[0].count, 1);
        // outside the window the same line is a new row
        record_note_at("key_serve", "refused: requester cannot view the channel", 1_000 + NOTE_COLLAPSE_MS + 6_000);
        assert_eq!(note_entries().len(), 3);
        clear_notes();
    }
}
