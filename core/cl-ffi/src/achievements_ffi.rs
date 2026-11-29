//! FFI for the achievements lane (docs/handoff/achievements.md). JSON in / JSON out: the logic lives in
//! `cl_sync::achievements`, so Android and iOS draw identical states. A separate file so it merges cleanly.
use cl_sync::achievements::engine::CallSignal;

use super::ClEngine;

#[uniffi::export(async_runtime = "tokio")]
impl ClEngine {
    /// Everything the achievements page needs: `{items:[{id,name,description,tier,secret,starter,icon,unit,
    /// desktop_only,current,target,unlocked_month}], unlocked_count, total, points, level, next_level_points,
    /// most_played, eggs:{found,count,total,server_count,tier,tier_name,next_tier}}`.
    pub fn ach_snapshot(&self) -> String {
        self.engine.ach_snapshot().to_string()
    }

    /// Ids unlocked since the last call (the UI shows ONE toast per gather window). Anything unlocked while
    /// the UI was away is delivered here on the next call.
    pub fn ach_take_unlocks(&self) -> Vec<String> {
        self.engine.ach_take_unlocks()
    }

    /// The call / voice-channel lifecycle (`call_id` None = no call). Credits elapsed time first.
    pub fn ach_signal_call(&self, call_id: Option<String>, connected: bool, people: u32, is_host: bool) {
        // The engine schedules the debounced publish with `tokio::spawn`: enter the runtime first, or a call from the UI thread only marks the slot dirty.
        let _rt = self.rt.enter();
        self.engine.ach_signal_call(call_id.map(|id| CallSignal { id, connected, people: people as u64, is_host }));
    }

    /// Flush elapsed call time (the app calls this every 30 s while a call is up).
    pub fn ach_tick(&self) {
        // The engine schedules the debounced publish with `tokio::spawn`: enter the runtime first, or a call from the UI thread only marks the slot dirty.
        let _rt = self.rt.enter();
        self.engine.ach_tick();
    }

    /// Account facts the rules read: creation time (epoch ms), whether the profile is customized, and the
    /// phone's UTC offset in minutes (local-day streak, 2-5 am rule). Re-evaluates every rule.
    pub fn ach_set_context(&self, created_ms: Option<i64>, profile_custom: bool, tz_offset_min: i32) {
        // The engine schedules the debounced publish with `tokio::spawn`: enter the runtime first, or a call from the UI thread only marks the slot dirty.
        let _rt = self.rt.enter();
        self.engine.ach_set_context(created_ms, profile_custom, tz_offset_min as i64);
    }

    /// An easter egg fired. True the first time this id is found.
    pub fn ach_record_egg(&self, egg_id: String) -> bool {
        // The engine schedules the debounced publish with `tokio::spawn`: enter the runtime first, or a call from the UI thread only marks the slot dirty.
        let _rt = self.rt.enter();
        self.engine.ach_record_egg(&egg_id)
    }

    /// Silently adopt the unlocks the server already holds for this account (new phone / reinstall), so
    /// they are neither re-earned nor announced. Call before `ach_set_context` at boot. Best effort.
    pub async fn ach_adopt_server(&self) {
        let e = self.engine.clone();
        let _ = self.rt.spawn(async move { e.ach_adopt_server().await }).await;
    }

    /// Mirror the unlocked ids and found eggs to the server (best effort; safe to call often).
    /// Returns `{unlockedPushed, eggTierUp: {tier,name,count}|null}`.
    pub async fn ach_push_now(&self) -> String {
        let e = self.engine.clone();
        self.rt.spawn(async move { e.ach_push_now().await }).await.map(|v| v.to_string()).unwrap_or_else(|_| "{}".into())
    }
}

/// The level the points reach (desktop `levelForPoints`).
#[uniffi::export]
pub fn ach_level_for_points(points: u64) -> u64 {
    cl_sync::achievements::levels::level_for_points(points)
}

// ── moments + small egg trackers (docs/handoff/eggs-cosmetics.md) ───────────────────────────────────────────────

#[derive(uniffi::Record)]
pub struct EggWindowFfi {
    pub times: Vec<i64>,
    pub fire: bool,
}

#[derive(uniffi::Record)]
pub struct VersionTapFfi {
    pub count: u32,
    pub note: Option<String>,
    pub activate: bool,
}

#[derive(uniffi::Record)]
pub struct SearchNoteFfi {
    pub pool: Vec<String>,
    pub egg: Option<String>,
}

#[uniffi::export]
impl ClEngine {
    /// May this moment play now (ledger policy + the rarity die; `roll` in [0,1))? Records nothing.
    pub fn moment_due(&self, id: String, now_ms: i64, tz_offset_min: i32, roll: f64) -> bool {
        self.engine.moment_due_now(&id, now_ms, tz_offset_min as i64, roll)
    }
    /// The host starts the moment: claim the ledger entry (spending what it yields to) and credit the egg. False = drop it.
    pub fn moment_claim(&self, id: String, now_ms: i64, tz_offset_min: i32) -> bool {
        let _rt = self.rt.enter();
        self.engine.moment_claim(&id, now_ms, tz_offset_min as i64)
    }
    /// Clock-driven moments due now (new-year, anniversary, leap-day, pi-day, coffee).
    pub fn moment_clock_due(&self, now_ms: i64, tz_offset_min: i32, open_since_ms: i64) -> Vec<String> {
        self.engine.moment_clock_due(now_ms, tz_offset_min as i64, open_since_ms)
    }
    /// A call's media room connected: counts it; Some("call-100") on the 100th.
    pub fn moment_call_connected(&self) -> Option<String> {
        self.engine.moment_call_connected()
    }
    /// A server was created (`owned_before` None = the list was not loaded): Some("first-server") on your first.
    pub fn moment_server_created(&self, owned_before: Option<u32>) -> Option<String> {
        self.engine.moment_server_created(owned_before)
    }
    /// Desktop `claimEggNow` for the rate-limited eggs (alone-echo, status-flap, group-of-two bookkeeping).
    pub fn egg_claim(&self, id: String, now_ms: i64, max_times: Option<u64>, cooldown_ms: Option<i64>) -> bool {
        self.engine.egg_claim(&id, now_ms, max_times, cooldown_ms)
    }
    /// How many times this ledger id has fired on this phone.
    pub fn egg_seen_count(&self, id: String) -> u64 {
        self.engine.egg_seen_count(&id)
    }
}

/// The moment registry: JSON `[{id, mode, timeline, duration_ms, shown, headline, line, wait_for_idle, action_label, action_stays}]`.
#[uniffi::export]
pub fn moment_catalog() -> String {
    cl_sync::achievements::moments::catalog_json().to_string()
}
/// 11:11 / 23:11 local.
#[uniffi::export]
pub fn moment_is_wish_time(now_ms: i64, tz_offset_min: i32) -> bool {
    cl_sync::achievements::moments::is_wish_time(now_ms, tz_offset_min as i64)
}
/// New Year's midnight while in a call.
#[uniffi::export]
pub fn moment_nye_call_due(now_ms: i64, in_call: bool, tz_offset_min: i32) -> bool {
    cl_sync::achievements::moments::nye_call_due(now_ms, in_call, tz_offset_min as i64)
}
#[uniffi::export]
pub fn moment_ms_until_new_year(now_ms: i64, tz_offset_min: i32) -> i64 {
    cl_sync::achievements::moments::ms_until_new_year(now_ms, tz_offset_min as i64)
}
/// A count just crossed `n` (seen, not loaded).
#[uniffi::export]
pub fn moment_crossed_milestone(prev: Option<i64>, cur: Option<i64>, n: i64) -> bool {
    cl_sync::achievements::moments::crossed_milestone(prev, cur, n)
}
/// A reaction to your own message: 10 in two minutes fires `self-fan`.
#[uniffi::export]
pub fn egg_self_react(times: Vec<i64>, now_ms: i64) -> EggWindowFfi {
    let (times, fire) = cl_sync::achievements::moments::self_react(&times, now_ms);
    EggWindowFfi { times, fire }
}
/// A status change: the 6th inside a minute fires `status-flap`.
#[uniffi::export]
pub fn egg_flap_step(times: Vec<i64>, now_ms: i64) -> EggWindowFfi {
    let (times, fire) = cl_sync::achievements::moments::flap_step(&times, now_ms);
    EggWindowFfi { times, fire }
}
/// Mic toggled: 5 inside 2.5 s fires `mute-dizzy` (the window with the new toggle in it; `fire` on exactly the 5th).
#[uniffi::export]
pub fn egg_mic_step(times: Vec<i64>, now_ms: i64) -> EggWindowFfi {
    let times = cl_sync::achievements::moments::push_within(&times, now_ms, cl_sync::achievements::moments::MIC_DIZZY_WINDOW_MS);
    let fire = times.len() == cl_sync::achievements::moments::MIC_DIZZY_AT;
    EggWindowFfi { times, fire }
}
/// A tap on the version row (`dev_on` = developer mode already on).
#[uniffi::export]
pub fn egg_version_tap(prev_count: u32, prev_at_ms: i64, now_ms: i64, dev_on: bool) -> VersionTapFfi {
    let (count, note, activate) = cl_sync::achievements::moments::version_tap(prev_count, prev_at_ms, now_ms, dev_on);
    VersionTapFfi { count, note, activate }
}
/// A settings-search query's playful/factual note pool and the egg it earns (None = no note).
#[uniffi::export]
pub fn egg_settings_search(query: String) -> Option<SearchNoteFfi> {
    cl_sync::achievements::moments::settings_search_pool(&query)
        .map(|(p, egg)| SearchNoteFfi { pool: p.iter().map(|s| s.to_string()).collect(), egg: egg.map(String::from) })
}
/// A named line pool (`group_of_two_titles|group_of_two_bodies|alone_echo|status_flap|dev_mode|draft_erased|empty_send|on_the_hour|ancient_chats`).
#[uniffi::export]
pub fn egg_pool(name: String) -> Vec<String> {
    cl_sync::achievements::moments::pool(&name).iter().map(|s| s.to_string()).collect()
}

#[uniffi::export]
impl ClEngine {
    /// keepsake-rain with one of your My Emojis: hand the image to your accepted friends (end-to-end encrypted, device to
    /// device, desktop `shareStatusEmoji`). Queues a hidden `profile_update` per friend who lacks it; returns how many.
    pub fn share_keepsake_emoji(&self, emoji_id: String) -> u32 {
        let _rt = self.rt.enter();
        self.engine.share_personal_emoji_with_friends(&emoji_id)
    }
}

// ── "Match my banner / avatar" (desktop utils/palette.ts; profile-fixes lane) ───────────────────────────────────

#[derive(uniffi::Record)]
pub struct ThemePairFfi {
    pub primary: String,
    pub accent: String,
}

#[derive(uniffi::Record)]
pub struct ImageThemesFfi {
    /// Up to four proposals, best first (empty when the image has no readable colour).
    pub themes: Vec<ThemePairFfi>,
    /// Distinct readable colours from the image, for the colour picker's "From your banner" row.
    pub suggested: Vec<String>,
}

/// Themes from an image's colours: `rgba` is the decoded picture scaled to about 64 px on its long side (4 bytes per pixel).
#[uniffi::export]
pub fn themes_from_image(rgba: Vec<u8>) -> ImageThemesFfi {
    let pal = cl_sync::palette::palette_from_pixels(&rgba, 6, 10);
    ImageThemesFfi {
        themes: cl_sync::palette::themes_from_palette(&pal, 4).into_iter().map(|t| ThemePairFfi { primary: t.primary, accent: t.accent }).collect(),
        suggested: cl_sync::palette::suggested_colours(&pal, 6),
    }
}
