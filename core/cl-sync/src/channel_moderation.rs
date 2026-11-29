//! SLOWMODE and AGE-RESTRICTED (18+) server text channels — the client side of monorepo commit 0fdb6d9cc
//! (`packages/shared/channel-settings.ts`, desktop `utils/channelModeration.ts`, `AgeGatePane.tsx`,
//! `ChannelModerationSection.tsx`, `pendingSend.ts`, `deliveryQueue.ts`; API `channel-messages.service.ts`,
//! `age-gate.controller.ts`, `channels.service.ts`).
//!
//! EVERYTHING here is presentation. The API enforces both: slowmode on the channel message POST (429
//! `SLOWMODE_ACTIVE` with `retry_after_ms`), the age gate on every history / pins / saves read and on posting (403
//! `AGE_RESTRICTED_UNCONFIRMED`), and it leaves unconfirmed accounts out of the live fan-out and push wake. A countdown
//! that disagrees with the server is corrected by the server's answer; a gate this device skipped is still answered 403.
//!
//! Nothing is persisted: the slowmode clock is a few seconds of in-memory state (desktop module state, the server holds
//! the real one), and the 18+ confirmation lives on the ACCOUNT, server-side (`POST /age-gate/acknowledge`), so every
//! device agrees. Like desktop it is a self-attestation ("I'm 18 or older"), never a date of birth.
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use cl_net::NetError;
use serde_json::{json, Value};

use crate::engine::Engine;
use crate::server_admin::bits;
use crate::servers::Channel;
use crate::{Result, SyncError};

/// Discord's slowmode ladder, in seconds (shared `SLOWMODE_OPTIONS_SECONDS`). 0 = off. Display order.
pub const SLOWMODE_OPTIONS_SECONDS: [u32; 14] = [0, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200, 21600];
/// The 429 `code` a send gets inside a slowmode window.
pub const SLOWMODE_ERROR_CODE: &str = "SLOWMODE_ACTIVE";
/// The 403 `code` a read / post of an age-restricted channel gets before the account confirmed 18+.
pub const AGE_GATE_ERROR_CODE: &str = "AGE_RESTRICTED_UNCONFIRMED";

/// Desktop `ChannelModerationSection` hints (verbatim).
pub const SLOWMODE_HINT: &str = "How long each member must wait between messages. Moderators with Manage Messages or Manage Channels are exempt.";
pub const AGE_RESTRICTED_HINT: &str = "Members must confirm they are 18 or older before they can open this channel. Its messages stay hidden until they do.";
/// Desktop `AgeGatePane` copy (verbatim).
pub const AGE_GATE_TITLE: &str = "This channel is age-restricted";
pub const AGE_GATE_BODY: &str = "You must be 18 or older to view it. We only remember that you confirmed, on your account, so this is asked once. Messages here stay hidden until you do.";
pub const AGE_GATE_CONFIRM: &str = "I\u{2019}m 18 or older, continue";
pub const AGE_GATE_SAVE_FAILED: &str = "Couldn\u{2019}t save that. Check your connection and try again.";
/// A server that predates the feature (whitelist 400 / 404 / 503) — our words, never the raw server text.
pub const UNAVAILABLE_MESSAGE: &str = "Slowmode and age-restricted channels aren\u{2019}t available on this Cipherline server yet.";

pub fn is_valid_slowmode_seconds(n: u32) -> bool { SLOWMODE_OPTIONS_SECONDS.contains(&n) }

/// "Off", "5 seconds", "1 minute", "2 hours" (shared `slowmodeLabel`).
pub fn slowmode_label(seconds: u32) -> String {
    if seconds == 0 { return "Off".into(); }
    let plural = |n: u32, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if seconds < 60 { return plural(seconds, "second"); }
    if seconds < 3600 { return plural(seconds / 60, "minute"); }
    plural(seconds / 3600, "hour")
}

/// Compact header chip: "5s", "1m", "2h" (shared `slowmodeShort`).
pub fn slowmode_short(seconds: u32) -> String {
    if seconds == 0 { return "Off".into(); }
    if seconds < 60 { return format!("{seconds}s"); }
    if seconds < 3600 { return format!("{}m", seconds / 60); }
    format!("{}h", seconds / 3600)
}

/// "0:23", "12:05", "1:02:00" (desktop `formatCountdown`, rounds UP to the whole second).
pub fn format_countdown(ms: u64) -> String {
    let total = ms.div_ceil(1000);
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

/// Does this member skip slowmode? Same rule as the server: MANAGE_MESSAGES or MANAGE_CHANNELS in the channel
/// (owner / ADMINISTRATOR resolve to every bit). UX only.
pub fn is_slowmode_exempt(perms: u64) -> bool { perms & (bits::MANAGE_MESSAGES | bits::MANAGE_CHANNELS) != 0 }

/// Is this channel age-restricted AND not yet confirmed by this account? (desktop `isChannelAgeGated`)
pub fn is_age_gated(ch: &Channel) -> bool { ch.age_restricted && ch.age_gate_confirmed != Some(true) }

/// The channel's slowmode for THIS member: 0 when off or exempt.
pub fn effective_slowmode(ch: &Channel) -> u32 {
    if ch.kind != "text" || is_slowmode_exempt(ch.my_permissions.parse().unwrap_or(0)) { 0 } else { ch.slowmode_seconds }
}

pub fn is_slowmode_error(e: &NetError) -> bool { matches!(e, NetError::Api { status: 429, code: Some(c), .. } if c == SLOWMODE_ERROR_CODE) }

/// Milliseconds the server says to wait, for a slowmode refusal (cl-net folds the body's `retry_after_ms` into seconds).
pub fn slowmode_retry_ms(e: &NetError) -> Option<u64> {
    if !is_slowmode_error(e) { return None; }
    match e { NetError::Api { retry_after: Some(s), .. } if *s > 0 => Some(s * 1000), _ => None }
}

pub fn is_age_gate_error(e: &NetError) -> bool { matches!(e, NetError::Api { status: 403, code: Some(c), .. } if c == AGE_GATE_ERROR_CODE) }

/// The failed-message reason (desktop `sendFailureReason`), or `None` when the error is neither.
pub fn failure_reason(e: &NetError) -> Option<String> {
    if is_slowmode_error(e) {
        return Some(match slowmode_retry_ms(e) { Some(ms) => format!("Slowmode: wait {}", format_countdown(ms)), None => "Slowmode is on in this channel".into() });
    }
    is_age_gate_error(e).then(|| "Confirm you are 18 or older to use this channel".into())
}

/// The toast / refusal line when a send is held back inside the window (desktop's "Slowmode is on" toast body).
pub fn slowmode_refusal_text(left_ms: u64) -> String { format!("Slowmode is on. You can send another message in {}.", format_countdown(left_ms)) }

/// A channel-settings write failure in our words (an old server's whitelist 400, 404, 503 → "not available yet").
pub fn settings_error_message(e: &NetError) -> String {
    match e {
        NetError::Api { status: 400, message, .. } if message.contains("should not exist") => UNAVAILABLE_MESSAGE.into(),
        NetError::Api { status: 404 | 405 | 503, .. } => UNAVAILABLE_MESSAGE.into(),
        NetError::Api { status: 403, .. } => "You don\u{2019}t have permission to manage this channel.".into(),
        NetError::Api { status: 429, .. } => "Too many changes at once. Wait a few seconds and try again.".into(),
        NetError::Offline(_) | NetError::Timeout => "Couldn\u{2019}t reach the server. Check your connection and try again.".into(),
        _ => "Couldn\u{2019}t save the channel settings. Try again.".into(),
    }
}

// ── the per-channel slowmode clock (desktop module state) ────────────────────────────────

/// `user:channel` → the instant (ms) the window ends. Pure over an explicit `now` so it is unit-tested.
#[derive(Default, Debug)]
pub struct SlowmodeClock { until: HashMap<String, i64> }

impl SlowmodeClock {
    fn key(user: &str, channel: &str) -> String { format!("{user}:{channel}") }
    /// Open the window the server will enforce, starting `now`.
    pub fn start(&mut self, user: &str, channel: &str, ms: u64, now: i64) {
        if ms > 0 { self.until.insert(Self::key(user, channel), now + ms as i64); }
    }
    /// Milliseconds left (0 = free); an expired window is dropped.
    pub fn left(&mut self, user: &str, channel: &str, now: i64) -> u64 {
        let k = Self::key(user, channel);
        match self.until.get(&k) {
            None => 0,
            Some(t) if *t <= now => { self.until.remove(&k); 0 }
            Some(t) => (*t - now) as u64,
        }
    }
    /// The slowmode was switched off or lowered: drop / shorten a window that outlives it.
    pub fn clamp(&mut self, user: &str, channel: &str, max_ms: u64, now: i64) {
        let k = Self::key(user, channel);
        if let Some(t) = self.until.get(&k).copied() {
            if t - now > max_ms as i64 { if max_ms == 0 { self.until.remove(&k); } else { self.until.insert(k, now + max_ms as i64); } }
        }
    }
}

fn clock() -> &'static Mutex<SlowmodeClock> {
    static C: OnceLock<Mutex<SlowmodeClock>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn now() -> i64 { cl_net::api::now_ms() }

impl Engine {
    /// The cached channel row (any server).
    pub fn cached_channel(&self, channel_id: &str) -> Option<Channel> {
        let sid = self.server_of_channel(channel_id)?;
        self.server_layout(&sid)?.channels.into_iter().find(|c| c.channel_id == channel_id)
    }

    /// Age-restricted and not confirmed by this account: nothing of the channel is fetched, decrypted, previewed or notified.
    pub fn channel_age_gated(&self, channel_id: &str) -> bool {
        self.cached_channel(channel_id).is_some_and(|c| is_age_gated(&c))
    }

    /// The server refused this channel's history as unconfirmed (a stale cached list said otherwise): flag it so the gate shows.
    pub(crate) fn mark_channel_age_gated(&self, channel_id: &str) {
        self.update_cached_channels(|c| {
            if c.channel_id != channel_id || is_age_gated(c) { return false; }
            c.age_restricted = true;
            c.age_gate_confirmed = Some(false);
            true
        });
    }

    /// "I'm 18 or older, continue": one confirmation per ACCOUNT, so every age-restricted channel in every cached server opens.
    pub async fn confirm_age_gate(&self) -> Result<()> {
        let r: std::result::Result<Value, NetError> = self.api.request(cl_net::reqwest::Method::POST, "/age-gate/acknowledge", Some(&json!({})), true).await;
        if let Err(e) = r {
            // Desktop shows the server's `message` when there is one; ours otherwise. Never a raw framework 404 page.
            let msg = match &e {
                NetError::Api { status: 400 | 403 | 409 | 422, message, .. } if !message.trim().is_empty() && message.len() < 200 => message.trim().to_owned(),
                _ => AGE_GATE_SAVE_FAILED.into(),
            };
            return Err(SyncError::State(msg));
        }
        self.update_cached_channels(|c| {
            if !c.age_restricted || c.age_gate_confirmed == Some(true) { return false; }
            c.age_gate_confirmed = Some(true);
            true
        });
        Ok(())
    }

    /// Change a text channel's slowmode and/or age restriction (only a CHANGE is sent; `None` = untouched).
    pub async fn set_channel_moderation(&self, server_id: &str, channel_id: &str, slowmode_seconds: Option<u32>, age_restricted: Option<bool>) -> Result<()> {
        let before = self.cached_channel(channel_id);
        let mut body = serde_json::Map::new();
        if let Some(s) = slowmode_seconds {
            if !is_valid_slowmode_seconds(s) { return Err(SyncError::State("Pick one of the slowmode options.".into())); }
            if before.as_ref().is_none_or(|c| c.slowmode_seconds != s) { body.insert("slowmode_seconds".into(), s.into()); }
        }
        if let Some(a) = age_restricted {
            if before.as_ref().is_none_or(|c| c.age_restricted != a) { body.insert("age_restricted".into(), a.into()); }
        }
        if body.is_empty() { return Ok(()); }
        let r: std::result::Result<Value, NetError> = self.api.request(cl_net::reqwest::Method::PATCH, &format!("/servers/{server_id}/channels/{channel_id}"), Some(&Value::Object(body)), true).await;
        r.map_err(|e| SyncError::State(settings_error_message(&e)))?;
        let _ = self.refresh_server_layout(server_id).await;
        Ok(())
    }

    /// Milliseconds left in this member's slowmode window for the channel (0 = may send). Clamped to the channel's CURRENT
    /// interval so an admin lowering / switching it off frees the composer at once.
    pub fn slowmode_left_ms(&self, channel_id: &str) -> u64 {
        let Some(me) = self.user_id() else { return 0 };
        let max = self.cached_channel(channel_id).map(|c| c.slowmode_seconds as u64 * 1000).unwrap_or(0);
        let mut k = clock().lock().unwrap();
        let n = now();
        k.clamp(&me, channel_id, max, n);
        k.left(&me, channel_id, n)
    }

    /// The refusal a NEW message gets while the window runs (the draft stays; the server would refuse it anyway).
    pub(crate) fn slowmode_refusal(&self, channel_id: &str) -> Option<SyncError> {
        let ch = self.cached_channel(channel_id)?;
        if effective_slowmode(&ch) == 0 { return None; }
        let left = self.slowmode_left_ms(channel_id);
        (left > 0).then(|| SyncError::State(slowmode_refusal_text(left)))
    }

    /// A new message is going out in this channel: open the window the server will enforce.
    pub(crate) fn note_slowmode_send(&self, channel_id: &str) {
        let (Some(me), Some(ch)) = (self.user_id(), self.cached_channel(channel_id)) else { return };
        let s = effective_slowmode(&ch);
        if s > 0 { clock().lock().unwrap().start(&me, channel_id, s as u64 * 1000, now()); }
    }

    /// The server's word on a refused send overrides our guess: a slowmode 429 sets the window to its `retry_after_ms`;
    /// any other failure closes the optimistic window (it was a phantom).
    pub(crate) fn note_slowmode_error(&self, channel_id: &str, e: &NetError) {
        let Some(me) = self.user_id() else { return };
        let mut k = clock().lock().unwrap();
        match slowmode_retry_ms(e) {
            Some(ms) => k.start(&me, channel_id, ms, now()),
            None => k.clamp(&me, channel_id, 0, now()),
        }
    }
}

#[cfg(test)]
#[path = "channel_moderation_tests.rs"]
mod tests;
