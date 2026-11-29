//! FFI for the notification rules (notify-settings lane). The rules themselves live in
//! `cl_sync::notify_rules` (desktop's `resolveNotification` / `computeDnd` / `matchesKeyword` /
//! `trayBadgeCount`); the apps only say what they know (app on screen, in a call, the local
//! time) and post what the core allows.
use super::ClEngine;

#[derive(uniffi::Record)]
pub struct AlertContextFfi {
    /// The app is on screen.
    pub foreground: bool,
    pub active_conversation: Option<String>,
    pub in_call: bool,
    pub screensharing: bool,
    /// Local time: minutes after midnight, and 0 = Sunday.
    pub minute_of_day: u32,
    pub day_of_week: u32,
}

#[derive(uniffi::Record)]
pub struct AlertDecisionFfi {
    pub show: bool,
    pub sound: bool,
    /// App open and the message is for another chat: no system notification, but show an in-app
    /// banner and play the sound (`sound`) yourself.
    pub in_app: bool,
    /// Why it was held back (`master_off`, `app_open`, `active_conversation`, `dnd:<reason>`).
    pub reason: String,
}

#[uniffi::export]
impl ClEngine {
    /// Should this message banner be posted now (and with a sound)? Master switch, app open, the
    /// open conversation, Do Not Disturb (manual, schedule, in a call, sharing, status) with the
    /// mention exception.
    pub fn notif_alert(&self, conversation_id: String, is_mention: bool, ctx: AlertContextFfi) -> AlertDecisionFfi {
        let d = self.engine.notif_alert(&conversation_id, is_mention, &to_ctx(ctx));
        AlertDecisionFfi { show: d.show, sound: d.sound, in_app: d.in_app, reason: d.reason }
    }

    /// Why Do Not Disturb is on right now (`manual`, `schedule`, `status_dnd`, `status_away`,
    /// `in_call`, `screensharing`), or none.
    pub fn dnd_reason(&self, ctx: AlertContextFfi) -> Option<String> {
        self.engine.dnd_reason(&to_ctx(ctx)).map(str::to_owned)
    }

    /// Friends who accepted a request you sent since the last call (each announced once).
    pub fn take_friend_accepted_notices(&self) -> Vec<super::FriendNoticeFfi> {
        self.engine.take_friend_accepted_notices().into_iter().map(|p| super::FriendNoticeFfi { user_id: p.user_id, username: p.username }).collect()
    }

    /// A channel's own notification level (`all` | `mentions` | `none`), or none = follows its server.
    pub fn channel_notif_override(&self, channel_id: String) -> Option<String> {
        self.engine.channel_notif_override(&channel_id).map(|m| m.as_str().to_owned())
    }

    /// Set a channel's own level; `None` goes back to the server's.
    pub fn set_channel_notif_override(&self, channel_id: String, mode: Option<String>) -> Result<(), super::ClError> {
        let m = match mode { Some(s) => Some(cl_sync::server_ext::NotifMode::parse(&s).ok_or_else(|| super::ClError::Failed { message: "unknown level".into() })?), None => None };
        Ok(self.engine.set_channel_notif_override(&channel_id, m)?)
    }

    /// The app badge total by the user's badge rules (desktop `trayBadgeCount`).
    pub fn app_badge_count(&self) -> u32 {
        self.engine.app_badge_count()
    }
}

/// Desktop `matchesKeyword`, for the settings screen's "test this keyword" and for tests.
#[uniffi::export]
pub fn keyword_matches(text: String, keywords: Vec<String>) -> Option<String> {
    cl_sync::notify_rules::matches_keyword(&text, &keywords)
}

/// Desktop's keyword input limit (60 characters).
#[uniffi::export]
pub fn max_keyword_len() -> u32 {
    cl_sync::notify_rules::MAX_KEYWORD_LEN as u32
}

fn to_ctx(c: AlertContextFfi) -> cl_sync::notify_rules::AlertContext {
    cl_sync::notify_rules::AlertContext {
        foreground: c.foreground, active_conversation: c.active_conversation, in_call: c.in_call,
        screensharing: c.screensharing, minute_of_day: c.minute_of_day, day_of_week: c.day_of_week,
    }
}

// ── storage (settings → Storage → conversation storage) ────────────────────────────────

#[derive(uniffi::Record)]
pub struct ConvStorageFfi {
    pub id: String,
    pub title: String,
    /// `dm` | `group` | `channel` | `unknown`.
    pub kind: String,
    pub bytes: u64,
    pub messages: u32,
    pub attachments: u32,
    pub orphaned: bool,
}

#[derive(uniffi::Record)]
pub struct StorageOverviewFfi {
    pub rows: Vec<ConvStorageFfi>,
    pub total_bytes: u64,
    pub total_messages: u32,
}

#[derive(uniffi::Record)]
pub struct PurgeWindowFfi {
    /// Milliseconds; 0 = Everything.
    pub older_than_ms: i64,
    pub label: String,
}

/// Desktop `PURGE_OPTIONS`.
#[uniffi::export]
pub fn purge_windows() -> Vec<PurgeWindowFfi> {
    cl_sync::storage_stats::PURGE_WINDOWS.iter().map(|(ms, l)| PurgeWindowFfi { older_than_ms: *ms, label: (*l).to_owned() }).collect()
}

#[uniffi::export]
impl ClEngine {
    /// Every chat with history on this device, largest first (desktop "Conversation storage").
    pub fn conversation_storage(&self) -> StorageOverviewFfi {
        let (rows, total_bytes, total_messages) = self.engine.conversation_storage();
        StorageOverviewFfi {
            rows: rows.into_iter().map(|c| ConvStorageFfi { id: c.id, title: c.title, kind: c.kind, bytes: c.bytes, messages: c.messages, attachments: c.attachments, orphaned: c.orphaned }).collect(),
            total_bytes, total_messages,
        }
    }

    /// How many messages "clear history older than…" would remove (the confirm's count).
    pub fn purge_preview(&self, conversation_id: String, older_than_ms: i64) -> u32 {
        self.engine.purge_preview(&conversation_id, older_than_ms)
    }

    /// Clear a chat's local history older than a window (0 = everything). Local only.
    pub fn clear_history_older_than(&self, conversation_id: String, older_than_ms: i64) -> u32 {
        self.engine.clear_history_older_than(&conversation_id, older_than_ms)
    }

    /// "Clear All Local Messages".
    /// A server's "Purge older than…" (this device only; pinned/saved kept): how many it removes / remove them.
    pub fn server_purge_preview(&self, server_id: String, older_than_ms: i64) -> u32 {
        self.engine.server_purge_preview(&server_id, older_than_ms)
    }

    pub fn server_purge(&self, server_id: String, older_than_ms: i64) -> u32 {
        self.engine.server_purge(&server_id, older_than_ms)
    }

    pub fn clear_all_local_history(&self) -> u32 {
        self.engine.clear_all_local_history()
    }

    // ── first-run storage prompt ──

    /// This device has never chosen how long to keep history: ask (desktop DeviceStorageSetupModal).
    pub fn device_setup_needed(&self) -> bool {
        self.engine.device_setup_needed()
    }

    /// Save the prompt's choices: (chat type dm|group|server, messages, attachments) triples.
    pub fn save_device_setup(&self, choices: Vec<SetupChoiceFfi>, how: String) -> Result<(), super::ClError> {
        let c: Vec<_> = choices.into_iter().map(|c| (c.chat_type, c.messages, c.attachments)).collect();
        Ok(self.engine.save_device_setup(&c, &how)?)
    }

    pub fn mark_device_setup_done(&self, how: String) {
        self.engine.mark_device_setup_done(&how)
    }
}

#[derive(uniffi::Record)]
pub struct SetupChoiceFfi {
    pub chat_type: String,
    pub messages: String,
    pub attachments: String,
}

/// Desktop `RECOMMENDED_RETENTION`.
#[uniffi::export]
pub fn recommended_device_setup() -> Vec<SetupChoiceFfi> {
    cl_sync::device_setup::RECOMMENDED.iter().map(|(t, m, a)| SetupChoiceFfi { chat_type: (*t).to_owned(), messages: (*m).to_owned(), attachments: (*a).to_owned() }).collect()
}

/// May the standalone first-run storage prompt be evaluated yet (onboarding resolved and not on screen)?
#[uniffi::export]
pub fn standalone_storage_prompt_may_ask(onboarding_resolved: bool, onboarding_active: bool) -> bool {
    cl_sync::device_setup::standalone_prompt_may_ask(onboarding_resolved, onboarding_active)
}

// ── diagnostics (settings → Advanced → Help & feedback, Troubleshooting logs) ──────────

#[derive(uniffi::Record)]
pub struct DiagCategoryFfi {
    pub id: String,
    pub title: String,
    pub hint: String,
}

#[derive(uniffi::Record, Clone, Default)]
pub struct CrashFfi {
    pub error_name: String,
    pub message: String,
    pub stack: Vec<String>,
    pub occurred_at: String,
}

#[derive(uniffi::Record)]
pub struct DeviceInfoFfi {
    pub platform: String,
    pub os_version: String,
    pub app_version: String,
    pub build_commit: String,
    pub channel: String,
    pub arch: String,
    pub cpu_cores: u32,
    pub ram_gb: f32,
}

#[derive(uniffi::Record, Clone)]
pub struct PerfRowFfi {
    /// Seconds before the report (<= 0).
    pub t_s: f64,
    pub ms: u32,
    /// A fixed word (`ui_frame_stall`), never anything the person did or saw.
    pub activity: String,
}

#[derive(uniffi::Record)]
pub struct ReportInputFfi {
    pub perf: Vec<PerfRowFfi>,
    pub category: String,
    pub description: String,
    pub reply_email: String,
    /// `manual` | `crash_prompt` | `auto_crash`.
    pub trigger: String,
    pub device: DeviceInfoFfi,
    pub crash: Option<CrashFfi>,
}

#[derive(uniffi::Record)]
pub struct DeliveryCountFfi {
    pub key: String,
    pub count: u32,
}

#[derive(uniffi::Record)]
pub struct ReportSendFfi {
    pub ok: bool,
    /// `3F9A-12BC`, to read out to support.
    pub reference: Option<String>,
    pub reason: Option<String>,
    pub message: Option<String>,
}

fn crash_in(c: CrashFfi) -> cl_sync::diagnostics::CrashInput {
    cl_sync::diagnostics::CrashInput { error_name: c.error_name, message: c.message, stack: c.stack, occurred_at: c.occurred_at }
}

/// iOS crash capture: a Rust panic is turned into a pending-crash note at `path` (the phone's crash directory) before the
/// process goes down, so the next launch can offer to report what panicked (MetricKit alone reports the trap, not the
/// message). Installed once; chains to the previous hook. Writes one small file synchronously and nothing else.
#[uniffi::export]
pub fn diag_install_panic_hook(path: String) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let payload = info.payload();
            let msg = payload.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| payload.downcast_ref::<String>().cloned()).unwrap_or_default();
            let (file, line) = info.location().map(|l| (Some(l.file()), l.line())).unwrap_or((None, 0));
            let note = cl_sync::diagnostics::panic_note_json(file, line, &msg, cl_net::api::now_ms());
            let p = std::path::Path::new(&path);
            if let Some(dir) = p.parent() { let _ = std::fs::create_dir_all(dir); }
            let _ = std::fs::write(p, note);
            previous(info);
        }));
    });
}

#[uniffi::export]
pub fn diag_categories() -> Vec<DiagCategoryFfi> {
    // Phones have no screen-share capture or camera encoder tuning to report on in the same way,
    // but the categories are desktop's so a report is triaged the same way.
    cl_sync::diagnostics::CATEGORIES.iter().map(|(id, t, h)| DiagCategoryFfi { id: (*id).to_owned(), title: (*t).to_owned(), hint: (*h).to_owned() }).collect()
}

/// Desktop's reply-address check.
#[uniffi::export]
pub fn diag_valid_reply_email(email: String) -> bool {
    cl_sync::diagnostics::valid_reply_email(&email)
}

/// calls-ux-2 (B4): a call that never got going goes into the report's recent errors (kind + a scrubbed
/// one-line reason; in memory only, bounded — the same log failed sends use).
#[uniffi::export]
pub fn diag_record_failure(kind: String, message: String) {
    cl_sync::diagnostics::record_delivery(&kind, &message)
}

/// The scrubber, for showing the person what their own words become.
#[uniffi::export]
pub fn diag_scrub(text: String) -> String {
    cl_sync::diagnostics::scrub_text(&text)
}

#[uniffi::export]
impl ClEngine {
    /// The report body (schema 1, JSON text): the SAME text is previewed, shared and uploaded.
    pub fn diag_build_report(&self, input: ReportInputFfi) -> Result<String, super::ClError> {
        let d = input.device;
        let i = cl_sync::diagnostics::ReportInput {
            category: input.category, description: input.description, reply_email: input.reply_email, trigger: input.trigger,
            device: cl_sync::diagnostics::DeviceInfo {
                platform: d.platform, os_version: d.os_version, app_version: d.app_version, build_commit: d.build_commit,
                channel: d.channel, arch: d.arch, cpu_cores: d.cpu_cores, ram_gb: d.ram_gb,
            },
            crash: input.crash.map(crash_in),
            perf: input.perf.into_iter().map(|r| cl_sync::diagnostics::PerfRowInput { t_s: r.t_s, ms: r.ms, activity: r.activity }).collect(),
        };
        Ok(cl_sync::diagnostics::build_report(&self.engine, &i)?)
    }

    /// Upload exactly this text. Never throws: a failure comes back with desktop's wording.
    pub async fn diag_send_report(&self, body: String) -> ReportSendFfi {
        let e = self.engine.clone();
        match self.rt.spawn(async move { e.send_report(&body).await }).await {
            Ok(Ok(id)) => ReportSendFfi { ok: true, reference: id.as_deref().and_then(cl_sync::diagnostics::short_reference), reason: None, message: None },
            Ok(Err(reason)) => ReportSendFfi { ok: false, reference: None, message: Some(cl_sync::diagnostics::failure_copy(&reason).to_owned()), reason: Some(reason) },
            Err(_) => ReportSendFfi { ok: false, reference: None, reason: Some("server".into()), message: Some(cl_sync::diagnostics::failure_copy("server").to_owned()) },
        }
    }

    pub fn diag_auto_send_enabled(&self) -> bool { self.engine.auto_send_enabled() }
    pub fn diag_set_auto_send(&self, on: bool) { self.engine.set_auto_send_enabled(on) }
    /// Toggle on, under today's cap, not reported this week.
    pub fn diag_may_auto_send(&self, crash: CrashFfi) -> bool { self.engine.may_auto_send_crash(&crash_in(crash)) }
    pub fn diag_note_crash_sent(&self, crash: CrashFfi) { self.engine.note_crash_sent(&crash_in(crash)) }
}

#[uniffi::export]
pub fn diag_delivery_counts() -> Vec<DeliveryCountFfi> {
    cl_sync::diagnostics::delivery_counts().into_iter().map(|(key, count)| DeliveryCountFfi { key, count }).collect()
}

#[uniffi::export]
pub fn diag_delivery_report() -> String {
    cl_sync::diagnostics::delivery_report_text()
}

#[uniffi::export]
pub fn diag_clear_delivery() {
    cl_sync::diagnostics::clear_delivery()
}

#[uniffi::export]
impl ClEngine {
    /// Dev / diagnostics: what this phone holds locally per text channel (counts + newest rows), one JSON line each.
    pub fn delivery_probe(&self) -> String { self.engine.delivery_probe() }
}
