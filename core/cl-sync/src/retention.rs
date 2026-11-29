//! How long messages stay on this device — desktop's `useRetentionPolicy.ts`,
//! `retentionSweeper.ts`, `ConvRetentionSection.tsx` and `retentionTombstones.ts`.
//!
//! Entirely local: the server already deleted a DM envelope when it was acknowledged, and a
//! server channel's rows are only forgotten here (with a tombstone, so the next history fetch
//! does not bring them back). Nothing in this module talks to the network.
//!
//! The window that applies to a row:
//!   a per-chat choice (a DM or group's own, or the server's for a channel)
//!   > the default for that chat type (`storage.{dm,group,server}_{message,attachment}_retention`)
//!   > the global default (`storage.message_retention`, Forever; `storage.attachment_retention`, 24 hours).
//!
//! Attachments (and KLIPY GIFs) age with the attachment window, every other visible row with
//! the message window. Saved rows are kept forever. Taking a save off starts a 24-hour grace:
//! the row goes at the later of its natural end and 24 h after the unsave — even in a chat that
//! keeps everything, exactly as desktop does.
use std::sync::atomic::Ordering;

use cl_store::repo;
use serde_json::{json, Value};

use crate::engine::{Engine, EngineEvent};
use crate::Result;

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;
/// Grace after Remove from my saves (desktop UNSAVE_EXPIRY_MS).
pub const UNSAVE_GRACE_MS: i64 = DAY;
/// A sender's clock may run at most this far ahead before its timestamp is clamped.
const FUTURE_SKEW_MS: i64 = 5 * 60 * 1000;
/// Desktop sweeps every 5 minutes and when the window regains focus.
pub const SWEEP_INTERVAL_SECS: u64 = 5 * 60;

/// Message windows, least to most restrictive (desktop MSG_ORDER).
pub const MESSAGE_CHOICES: [&str; 6] = ["never", "1y", "6mo", "3mo", "1mo", "1wk"];
/// Attachment windows (desktop ATT_ORDER).
pub const ATTACHMENT_CHOICES: [&str; 7] = ["never", "1y", "6mo", "3mo", "1mo", "1wk", "24h"];
pub const DEFAULT_MESSAGE: &str = "never";
pub const DEFAULT_ATTACHMENT: &str = "24h";

/// A window's length; None = forever. A value this build does not know keeps everything —
/// desktop learned that an unparsable window must never mean "delete".
pub fn window_ms(choice: &str) -> Option<i64> {
    Some(match choice {
        "1y" => 365 * DAY,
        "6mo" => 182 * DAY,
        "3mo" => 91 * DAY,
        "1mo" => 30 * DAY,
        "1wk" => 7 * DAY,
        "24h" => DAY,
        _ => return None,
    })
}

pub fn choice_label(choice: &str) -> &'static str {
    match choice {
        "1y" => "1 year",
        "6mo" => "6 months",
        "3mo" => "3 months",
        "1mo" => "1 month",
        "1wk" => "1 week",
        "24h" => "24 hours",
        _ => "Forever",
    }
}

/// Which window a row ages with: `None` = never swept (rows that are not shown).
fn rule_for(kind: &str) -> Option<bool> {
    match kind {
        "" => None,
        "attachment" | "klipy_gif" => Some(true),
        _ => Some(false),
    }
}

/// The windows one chat uses.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatWindows {
    pub message: String,
    pub attachment: String,
}

/// What a row's retention looks like right now.
#[derive(Clone, Debug, PartialEq)]
pub struct RowRetention {
    /// Kept by retention: explicitly saved, or its window is Forever and it was never unsaved
    /// (desktop isEffectiveMsgSaved — what Save / Remove from my saves toggles).
    pub saved: bool,
    /// Explicitly saved by the user (the row's save glyph).
    pub explicit: bool,
    /// When the sweep will remove it (ms), or None.
    pub expires_at_ms: Option<i64>,
}

/// Desktop's countdown wording: `compact` for the row badge (`5h`, `3d`, `2w`, `4mo`, `!`),
/// `verbose` for the status line ("Deletes in 5 hours", "Deletion pending").
pub fn expiry_labels(remaining_ms: i64) -> (String, String) {
    if remaining_ms <= 0 {
        return ("!".into(), "Deletion pending".into());
    }
    let hours = remaining_ms as f64 / HOUR as f64;
    let days_f = remaining_ms as f64 / DAY as f64;
    let hrs = (hours.round() as i64).max(1);
    let days = (days_f.round() as i64).max(1);
    let compact = if hours < 24.0 {
        format!("{hrs}h")
    } else if days_f < 7.0 {
        format!("{days}d")
    } else if days_f < 60.0 {
        format!("{}w", ((days_f / 7.0).round() as i64).max(1))
    } else {
        format!("{}mo", ((days_f / 30.0).round() as i64).max(1))
    };
    let verbose = if hours < 24.0 {
        format!("Deletes in {hrs} hour{}", if hrs != 1 { "s" } else { "" })
    } else {
        let d = (hrs as f64 / 24.0).round() as i64;
        format!("Deletes in {d} day{}", if d != 1 { "s" } else { "" })
    };
    (compact, verbose)
}

/// The moment a row's window starts: the sender's time, clamped to when it arrived if the
/// sender's clock is ahead (desktop clampFutureTimestamp) — a message cannot outlive the
/// recipient's setting by claiming to come from the future.
fn anchor_ms(sent_at: &str, order_at: &str) -> i64 {
    let arrived = cl_crypto::time::parse_iso_ms(order_at);
    match (cl_crypto::time::parse_iso_ms(sent_at), arrived) {
        (Some(s), Some(a)) if s > a + FUTURE_SKEW_MS => a,
        (Some(s), _) => s,
        (None, Some(a)) => a,
        (None, None) => cl_net::api::now_ms(),
    }
}

/// One row's state under `w`.
pub fn row_retention(kind: &str, sent_at: &str, order_at: &str, saved: bool, unsaved_at: Option<i64>, w: &ChatWindows) -> RowRetention {
    let Some(media) = rule_for(kind) else {
        return RowRetention { saved: false, explicit: saved, expires_at_ms: None };
    };
    if saved {
        return RowRetention { saved: true, explicit: true, expires_at_ms: None };
    }
    let window = window_ms(if media { &w.attachment } else { &w.message });
    let sent = anchor_ms(sent_at, order_at);
    if let Some(unsaved) = unsaved_at {
        let grace = unsaved + UNSAVE_GRACE_MS;
        let at = match window { None => grace, Some(len) => (sent + len).max(grace) };
        return RowRetention { saved: false, explicit: false, expires_at_ms: Some(at) };
    }
    match window {
        None => RowRetention { saved: true, explicit: false, expires_at_ms: None },
        Some(len) => RowRetention { saved: false, explicit: false, expires_at_ms: Some(sent + len) },
    }
}

fn conv_key(conversation_id: &str) -> String {
    format!("conv_retention:{conversation_id}")
}
fn server_key(server_id: &str) -> String {
    format!("server_retention:{server_id}")
}

/// `dm` | `group` | `server`.
pub fn valid_chat_type(t: &str) -> bool {
    matches!(t, "dm" | "group" | "server")
}

impl Engine {
    /// `dm`, `group`, or `server` (a channel: not in the conversations table).
    pub fn chat_type(&self, conversation_id: &str) -> String {
        match self.with_read(|s| repo::conversation_type(s.conn(), conversation_id)).ok().flatten().as_deref() {
            Some("group") => "group".into(),
            Some(_) => "dm".into(),
            None => "server".into(),
        }
    }

    /// The default window for a chat type: its own setting, else the global one.
    pub fn retention_default(&self, chat_type: &str, attachment: bool) -> String {
        let what = if attachment { "attachment" } else { "message" };
        self.setting(&format!("storage.{chat_type}_{what}_retention"))
            .or_else(|| self.setting(&format!("storage.{what}_retention")))
            .unwrap_or_else(|| (if attachment { DEFAULT_ATTACHMENT } else { DEFAULT_MESSAGE }).into())
    }

    /// Set (or, with None, clear back to the global) a chat type's default. Rows now outside the
    /// window go with the next sweep (within 5 minutes), or at once with `sweep_retention`.
    pub fn set_retention_default(&self, chat_type: &str, attachment: bool, choice: Option<&str>) -> Result<()> {
        if !valid_chat_type(chat_type) {
            return Err(crate::SyncError::State("unknown chat type".into()));
        }
        if let Some(c) = choice {
            check_choice(c, attachment)?;
        }
        let what = if attachment { "attachment" } else { "message" };
        self.set_setting(&format!("storage.{chat_type}_{what}_retention"), choice)?;
        self.emit(EngineEvent::ConversationsChanged);
        Ok(())
    }

    fn override_key(&self, conversation_id: &str) -> Option<String> {
        if self.chat_type(conversation_id) == "server" {
            self.server_of_channel(conversation_id).map(|s| server_key(&s))
        } else {
            Some(conv_key(conversation_id))
        }
    }

    /// This chat's own windows (a channel's are its server's), or None = the defaults apply.
    pub fn chat_retention_override(&self, conversation_id: &str) -> Option<ChatWindows> {
        let key = self.override_key(conversation_id)?;
        let raw = self.with_read(|s| repo::meta_get(s.conn(), &key)).ok().flatten()?;
        let v: Value = serde_json::from_str(&raw).ok()?;
        Some(ChatWindows {
            message: v.get("messageRetention").and_then(Value::as_str).unwrap_or(DEFAULT_MESSAGE).into(),
            attachment: v.get("attachmentRetention").and_then(Value::as_str).unwrap_or(DEFAULT_ATTACHMENT).into(),
        })
    }

    /// The windows in force for a chat.
    pub fn chat_windows(&self, conversation_id: &str) -> ChatWindows {
        self.chat_retention_override(conversation_id).unwrap_or_else(|| {
            let t = self.chat_type(conversation_id);
            ChatWindows { message: self.retention_default(&t, false), attachment: self.retention_default(&t, true) }
        })
    }

    /// Give a chat its own windows (None = back to the defaults). Like the defaults, what falls
    /// outside goes with the next sweep, or at once with `sweep_retention(Some(chat))`.
    pub fn set_chat_retention(&self, conversation_id: &str, windows: Option<&ChatWindows>) -> Result<()> {
        let key = self.override_key(conversation_id).ok_or_else(|| crate::SyncError::State("This channel's server isn't loaded yet.".into()))?;
        match windows {
            Some(w) => {
                check_choice(&w.message, false)?;
                check_choice(&w.attachment, true)?;
                let v = json!({ "messageRetention": w.message, "attachmentRetention": w.attachment }).to_string();
                self.with_store(|s| repo::meta_set(s.conn(), &key, &v))?;
            }
            None => self.with_store(|s| repo::meta_delete(s.conn(), &key))?,
        }
        self.emit(EngineEvent::MessagesChanged(vec![conversation_id.into()]));
        Ok(())
    }

    /// How many rows `windows` would remove from this chat right now (the confirm before a
    /// shorter window: "Shortening to 1 week removes N messages now").
    pub fn retention_preview(&self, conversation_id: &str, windows: &ChatWindows) -> u32 {
        let now = cl_net::api::now_ms();
        let rows = self.with_read(|s| repo::sweep_candidates(s.conn(), Some(conversation_id), &cl_crypto::time::to_iso(now))).unwrap_or_default();
        rows.iter()
            .filter(|r| row_retention(&r.kind, &r.sent_at, &r.order_at, r.saved, r.unsaved_at, windows).expires_at_ms.is_some_and(|at| at <= now))
            .count() as u32
    }

    /// A row's retention state, for the thread.
    pub fn message_retention(&self, m: &repo::Message, w: &ChatWindows) -> RowRetention {
        let unsaved = self.with_read(|s| repo::unsaved_at(s.conn(), &m.id)).ok().flatten();
        row_retention(&m.kind, &m.sent_at, &m.order_at, m.saved, unsaved, w)
    }

    /// Remove everything whose window has passed (one chat, or all). Returns how many rows
    /// went. Runs in the caller's thread; it only touches the local database and media files.
    pub fn sweep_retention(&self, conversation_id: Option<&str>) -> u32 {
        // One sweep at a time (the timer, a foreground nudge and a settings change can meet).
        if self.sweeping.swap(true, Ordering::AcqRel) {
            return 0;
        }
        let now = cl_net::api::now_ms();
        // Nothing younger than the shortest possible window can be due.
        let horizon = cl_crypto::time::to_iso(now - DAY + FUTURE_SKEW_MS);
        let rows = self.with_store(|s| repo::sweep_candidates(s.conn(), conversation_id, &horizon)).unwrap_or_default();
        let mut windows: std::collections::HashMap<String, ChatWindows> = std::collections::HashMap::new();
        let mut changed: Vec<String> = Vec::new();
        let mut removed = 0u32;
        for r in rows {
            // Saved and pinned rows are kept (pin = save forever, desktop sweepRetention).
            if r.saved || self.with_store(|s| repo::is_pinned(s.conn(), &r.id)).unwrap_or(false) {
                continue;
            }
            let w = windows.entry(r.conversation_id.clone()).or_insert_with(|| self.chat_windows(&r.conversation_id)).clone();
            let due = row_retention(&r.kind, &r.sent_at, &r.order_at, false, r.unsaved_at, &w).expires_at_ms.is_some_and(|at| at <= now);
            if !due {
                continue;
            }
            if r.kind == "attachment" {
                self.drop_media_files(&r.id, &r.content_json);
            }
            let channel = self.chat_type(&r.conversation_id) == "server";
            let ok = self.with_store(|s| -> cl_store::Result<()> {
                let c = s.conn();
                if channel {
                    // The server keeps a channel's history: without this the next fetch re-adds it.
                    repo::mark_purged(c, &r.conversation_id, &r.id)?;
                    if let Some(sid) = &r.server_id {
                        repo::mark_purged(c, &r.conversation_id, sid)?;
                    }
                }
                repo::purge_message(c, &r.id)
            });
            if ok.is_ok() {
                removed += 1;
                if !changed.contains(&r.conversation_id) {
                    changed.push(r.conversation_id.clone());
                }
            }
        }
        self.sweeping.store(false, Ordering::Release);
        if !changed.is_empty() {
            self.emit(EngineEvent::MessagesChanged(changed));
            self.emit(EngineEvent::ConversationsChanged);
        }
        removed
    }

    /// Desktop's 5-minute sweep, for as long as the engine runs.
    pub(crate) fn spawn_retention_timer(&self) {
        let me = self.me.clone();
        // Only the newest start() keeps its loop (a second start() or a stop() retires this one).
        let (_, alive) = self.timer_generation("retention");
        let addr = self as *const Engine as usize;
        tokio::spawn(async move {
            let _loop = crate::key_rotation::LoopGuard::new(addr);
            let mut first = true;
            while alive() {
                let Some(e) = me.upgrade() else { break };
                // Background: nothing is looking and `nudge` sweeps the moment the app is back (battery). The sweep at start-up always runs.
                if !std::mem::take(&mut first) && !e.sweep_allowed() { drop(e); tokio::time::sleep(crate::key_rotation::timer_period(addr, SWEEP_INTERVAL_SECS)).await; continue; }
                let _ = tokio::task::spawn_blocking(move || e.sweep_retention(None)).await;
                tokio::time::sleep(crate::key_rotation::timer_period(addr, SWEEP_INTERVAL_SECS)).await;
            }
        });
    }
}

fn check_choice(c: &str, attachment: bool) -> Result<()> {
    let ok = if attachment { ATTACHMENT_CHOICES.contains(&c) } else { MESSAGE_CHOICES.contains(&c) };
    if ok { Ok(()) } else { Err(crate::SyncError::State(format!("unknown retention {c}"))) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(m: &str, a: &str) -> ChatWindows {
        ChatWindows { message: m.into(), attachment: a.into() }
    }
    fn iso(ms: i64) -> String {
        cl_crypto::time::to_iso(ms)
    }

    #[test]
    fn windows_and_labels_match_desktop() {
        assert_eq!(window_ms("1wk"), Some(7 * DAY));
        assert_eq!(window_ms("never"), None);
        assert_eq!(window_ms("2y"), None); // unknown keeps everything
        assert_eq!(expiry_labels(0), ("!".into(), "Deletion pending".into()));
        assert_eq!(expiry_labels(HOUR), ("1h".into(), "Deletes in 1 hour".into()));
        assert_eq!(expiry_labels(5 * HOUR), ("5h".into(), "Deletes in 5 hours".into()));
        assert_eq!(expiry_labels(3 * DAY), ("3d".into(), "Deletes in 3 days".into()));
        assert_eq!(expiry_labels(14 * DAY), ("2w".into(), "Deletes in 14 days".into()));
        assert_eq!(expiry_labels(91 * DAY), ("3mo".into(), "Deletes in 91 days".into()));
    }

    #[test]
    fn rows_follow_desktop_rules() {
        let t0 = 1_800_000_000_000i64;
        // Forever: effectively saved, no countdown.
        let r = row_retention("text", &iso(t0), &iso(t0), false, None, &w("never", "24h"));
        assert!(r.saved && !r.explicit && r.expires_at_ms.is_none());
        // Attachments age with the attachment window; KLIPY too.
        assert_eq!(row_retention("attachment", &iso(t0), &iso(t0), false, None, &w("never", "24h")).expires_at_ms, Some(t0 + DAY));
        assert_eq!(row_retention("klipy_gif", &iso(t0), &iso(t0), false, None, &w("never", "1wk")).expires_at_ms, Some(t0 + 7 * DAY));
        // Saved: kept, whatever the window.
        let r = row_retention("text", &iso(t0), &iso(t0), true, None, &w("1wk", "24h"));
        assert!(r.saved && r.explicit && r.expires_at_ms.is_none());
        // Unsaved in a Forever chat: 24 h after the unsave.
        assert_eq!(row_retention("text", &iso(t0), &iso(t0), false, Some(t0 + 5 * DAY), &w("never", "24h")).expires_at_ms, Some(t0 + 6 * DAY));
        // Unsaved: the later of the window's end and the grace.
        assert_eq!(row_retention("text", &iso(t0), &iso(t0), false, Some(t0), &w("1wk", "24h")).expires_at_ms, Some(t0 + 7 * DAY));
        assert_eq!(row_retention("text", &iso(t0), &iso(t0), false, Some(t0 + 7 * DAY), &w("1wk", "24h")).expires_at_ms, Some(t0 + 8 * DAY));
        // A sender clock in the future is clamped to arrival.
        assert_eq!(row_retention("text", &iso(t0 + 30 * DAY), &iso(t0), false, None, &w("1wk", "24h")).expires_at_ms, Some(t0 + 7 * DAY));
        // Rows with no kind are never touched.
        assert_eq!(row_retention("", &iso(t0), &iso(t0), false, None, &w("1wk", "24h")).expires_at_ms, None);
    }

    fn engine() -> std::sync::Arc<Engine> {
        Engine::open(crate::engine::EngineConfig {
            db_path: None,
            db_key: [7; 32],
            api: cl_net::ApiConfig {
                base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1/v1/ws".into(), app_version: "0.2.0".into(),
                platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![],
            },
            device_name: "test".into(),
            media_dir: None,
        })
        .unwrap()
    }

    #[test]
    fn the_sweep_removes_only_what_is_due() {
        let e = engine();
        let now = cl_net::api::now_ms();
        e.with_store(|s| {
            let c = s.conn();
            repo::upsert_conversation(c, &repo::Conversation { id: "dm".into(), kind: "dm".into(), title: None, other_user_id: None, created_at: iso(now - 400 * DAY), last_order_at: None, hidden_at: None }).unwrap();
            let add = |id: &str, conv: &str, kind: &str, age_days: i64, status: &str, saved: bool| {
                let at = iso(now - age_days * DAY);
                repo::insert_message(c, &repo::Message {
                    id: id.into(), conversation_id: conv.into(), author_user_id: Some("a".into()), author_device_id: None,
                    kind: kind.into(), content_json: "{}".into(), body_text: Some("x".into()), sent_at: at.clone(), order_at: at,
                    status: status.into(), edited_at: None, deleted: false, placeholder: false, saved, reply_to_id: None,
                }).unwrap();
            };
            add("old", "dm", "text", 10, "received", false);
            add("new", "dm", "text", 2, "received", false);
            add("saved", "dm", "text", 10, "received", true);
            add("pending", "dm", "text", 10, "pending", false);
            add("file", "dm", "attachment", 2, "received", false);
            add("ch-old", "chan", "text", 40, "received", false);
            repo::set_server_id(c, "ch-old", "srv-1").unwrap();
        });
        // Defaults (messages Forever, attachments 24 h): only the 2-day-old attachment goes.
        assert_eq!(e.sweep_retention(None), 1);
        assert!(e.with_store(|s| repo::message(s.conn(), "file")).unwrap().is_none());
        // This DM keeps messages a week: the 10-day-old row goes; saved and pending stay.
        e.set_chat_retention("dm", Some(&w("1wk", "24h"))).unwrap();
        assert_eq!(e.retention_preview("dm", &w("1wk", "24h")), 1);
        assert_eq!(e.sweep_retention(Some("dm")), 1);
        let left: Vec<String> = e.with_store(|s| repo::messages(s.conn(), "dm", 50)).unwrap().into_iter().map(|m| m.id).collect();
        assert_eq!(left, vec!["pending", "saved", "new"]);
        // Unsaving starts the 24 h grace instead of deleting at once.
        e.set_saved("saved", false).unwrap();
        assert_eq!(e.sweep_retention(Some("dm")), 0);
        // Server channels: a 30-day default removes the channel row and tombstones both its ids.
        e.set_retention_default("server", false, Some("1mo")).unwrap();
        assert_eq!(e.sweep_retention(None), 1);
        assert!(e.with_store(|s| repo::is_purged(s.conn(), "chan", "ch-old")).unwrap());
        assert!(e.with_store(|s| repo::is_purged(s.conn(), "chan", "srv-1")).unwrap());
        // The DM was not touched by the server default.
        assert_eq!(e.with_store(|s| repo::messages(s.conn(), "dm", 50)).unwrap().len(), 3);
    }
}
