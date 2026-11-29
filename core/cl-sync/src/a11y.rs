//! Accessibility preferences — desktop Settings → Accessibility (staging `utils/a11y/*.ts`), the
//! rules only. Every stored value uses desktop's own key and string format, so a desktop backup
//! restored on the phone (and the phone's backup restored on desktop) carries the choices over
//! (`backup/settings_map.rs`). Everything is validated on read: an unknown value is the default,
//! never an error, exactly like desktop's `parseReadability` / `parseMotionPrefs`.
//!
//! What lives here (spec: `docs/specs/accessibility.md`):
//! - Size: message text size (`cipherline_msg_text_px`, 12..24, default 15) and interface size
//!   (desktop's `uiScale`, 80..200 %, device-level — the phone keeps it per device too);
//! - Readability: density, font, line spacing, letter spacing, focus outline, underline links, time
//!   format, pop-up duration, space between message groups;
//! - Motion & effects: reduce motion, animated images, celebrations and effects
//!   (`cipherline_motion_prefs`, one JSON object), plus the two decorative switches under it.
//!
//! Phone-specific rules (where the OS has its own accessibility setting) are here too, so both apps
//! answer the same: the OS "Remove animations" / "Reduce Motion" always wins over "Allow full motion",
//! the in-app message text size multiplies the OS font scale only up to [`MAX_COMBINED_TEXT_SCALE`],
//! and the interface size is held to what the screen can lay out (desktop's display limit, for a
//! phone-sized layout minimum).
use serde_json::{json, Map, Value};

// ── keys (desktop's) ─────────────────────────────────────────────────────────────────────────

pub const MSG_TEXT_KEY: &str = "cipherline_msg_text_px";
pub const MOTION_KEY: &str = "cipherline_motion_prefs";
pub const GROUP_GAP_KEY: &str = "cipherline_a11y_group_gap";
/// Desktop keeps the interface size in the main process (`uiScale`, never backed up: device-level).
pub const UI_SCALE_KEY: &str = "uiScale";
/// Desktop `cipherline_ambient_motion` / `cipherline_seasonal_effects` ('1' / '0') ↔ the phone's own keys.
pub const AMBIENT_DESKTOP_KEY: &str = "cipherline_ambient_motion";
pub const SEASONAL_DESKTOP_KEY: &str = "cipherline_seasonal_effects";
pub const AMBIENT_NATIVE_KEY: &str = "appearance.ambient_motion";
pub const SEASONAL_NATIVE_KEY: &str = "appearance.seasonal_effects";
/// The phone's mirror of desktop's legacy `cipherline_gif_settings.autoPlayGifs`.
pub const AUTOPLAY_GIFS_NATIVE_KEY: &str = "appearance.autoplay_gifs";

/// Desktop `READABILITY_SPECS`: id, key, allowed values, default.
pub const READABILITY: &[(&str, &str, &[&str], &str)] = &[
    ("density", "cipherline_a11y_density", &["cozy", "compact"], "cozy"),
    ("font", "cipherline_a11y_font", &["default", "atkinson", "lexend", "opendyslexic"], "default"),
    ("leading", "cipherline_a11y_leading", &["normal", "relaxed"], "normal"),
    ("tracking", "cipherline_a11y_tracking", &["normal", "wide"], "normal"),
    ("focus", "cipherline_a11y_focus", &["off", "on"], "off"),
    ("links", "cipherline_a11y_links", &["off", "on"], "off"),
    ("time", "cipherline_a11y_time", &["auto", "12h", "24h"], "auto"),
    ("toast", "cipherline_a11y_toast", &["normal", "long", "sticky"], "normal"),
];

/// Every account-scoped key this module owns (all included in desktop's backup).
pub fn account_keys() -> Vec<&'static str> {
    let mut v: Vec<&'static str> = READABILITY.iter().map(|r| r.1).collect();
    v.extend([MSG_TEXT_KEY, GROUP_GAP_KEY, MOTION_KEY]);
    v
}

// ── size ─────────────────────────────────────────────────────────────────────────────────────

pub const MESSAGE_TEXT_STEPS: [u32; 8] = [12, 13, 14, 15, 16, 18, 20, 24];
pub const MESSAGE_TEXT_DEFAULT: u32 = 15;
/// OS font scale × in-app message text factor never exceeds this (the in-app size still applies
/// in full up to it, and never shrinks text below the OS size when the OS is already large).
pub const MAX_COMBINED_TEXT_SCALE: f32 = 2.6;

/// Desktop `parseMessageTextSize`: exactly two digits and a step, else the default.
pub fn parse_message_text_px(raw: Option<&str>) -> u32 {
    match raw {
        Some(s) if s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()) => {
            let n: u32 = s.parse().unwrap_or(MESSAGE_TEXT_DEFAULT);
            if MESSAGE_TEXT_STEPS.contains(&n) { n } else { MESSAGE_TEXT_DEFAULT }
        }
        _ => MESSAGE_TEXT_DEFAULT,
    }
}

/// The multiplier for conversation text (message bodies, composer, reply quotes, system rows, code)
/// on top of the OS font scale: `px / 15`, held so that `os_font_scale × factor ≤ 2.6`. When the
/// OS scale alone is already past that, the factor is 1 (the OS size, unchanged) for a larger pick
/// and the plain pick for a smaller one.
pub fn message_text_factor(px: u32, os_font_scale: f32) -> f32 {
    let px = if MESSAGE_TEXT_STEPS.contains(&px) { px } else { MESSAGE_TEXT_DEFAULT };
    let want = px as f32 / MESSAGE_TEXT_DEFAULT as f32;
    let os = if os_font_scale.is_finite() && os_font_scale > 0.0 { os_font_scale } else { 1.0 };
    if want <= 1.0 { return want; }
    let room = (MAX_COMBINED_TEXT_SCALE / os).max(1.0);
    want.min(room)
}

pub const UI_SCALE_STEPS: [u32; 8] = [80, 90, 100, 110, 125, 150, 175, 200];
pub const UI_SCALE_DEFAULT: u32 = 100;
/// The phone layout's minimum, in dp at 100 % (desktop's LAYOUT_MIN_CSS is 1000 x 600 for a window):
/// the narrow side must stay ≥ 320 dp (the smallest phone width the screens are built for) and the
/// long side ≥ 480 dp.
pub const LAYOUT_MIN_SHORT_DP: f32 = 320.0;
pub const LAYOUT_MIN_LONG_DP: f32 = 480.0;

pub fn parse_ui_scale(raw: Option<&str>) -> u32 {
    raw.and_then(|s| s.trim().parse::<u32>().ok()).filter(|n| UI_SCALE_STEPS.contains(n)).unwrap_or(UI_SCALE_DEFAULT)
}

/// Desktop `maxScaleForWorkArea`: the largest step at which the screen (`width_dp` x `height_dp`,
/// at 100 %, after the OS display size) still holds the layout minimum. 100 % is always allowed.
pub fn ui_scale_max(width_dp: f32, height_dp: f32) -> u32 {
    let (short, long) = if width_dp <= height_dp { (width_dp, height_dp) } else { (height_dp, width_dp) };
    let mut best = UI_SCALE_DEFAULT;
    for s in UI_SCALE_STEPS {
        let k = s as f32 / 100.0;
        if short / k + 0.01 >= LAYOUT_MIN_SHORT_DP && long / k + 0.01 >= LAYOUT_MIN_LONG_DP { best = best.max(s); }
    }
    best
}

/// Desktop `effectiveUiScale`: the stored size, held to what the screen fits.
pub fn effective_ui_scale(stored: u32, max: u32) -> u32 {
    let s = if UI_SCALE_STEPS.contains(&stored) { stored } else { UI_SCALE_DEFAULT };
    s.min(max.max(UI_SCALE_DEFAULT))
}

// ── readability ──────────────────────────────────────────────────────────────────────────────

fn spec(id: &str) -> Option<&'static (&'static str, &'static str, &'static [&'static str], &'static str)> {
    READABILITY.iter().find(|r| r.0 == id)
}

/// Desktop `parseReadability`: the stored value when allowed, else the default. Unknown id → "".
pub fn parse_readability(id: &str, raw: Option<&str>) -> String {
    match spec(id) {
        Some((_, _, values, def)) => raw.filter(|v| values.contains(v)).unwrap_or(def).to_string(),
        None => String::new(),
    }
}

pub const GROUP_GAP_MAX: u32 = 24;

/// Desktop `parseGroupGap`: an integer 0..24 written with one or two digits, else None ("the
/// density's own").
pub fn parse_group_gap(raw: Option<&str>) -> Option<u32> {
    let s = raw?;
    if s.is_empty() || s.len() > 2 || !s.bytes().all(|b| b.is_ascii_digit()) { return None; }
    s.parse::<u32>().ok().filter(|n| *n <= GROUP_GAP_MAX)
}

/// Desktop `effectiveGroupGap`: Cozy 12 px, Compact 4 px unless chosen.
pub fn effective_group_gap(density: &str, gap: Option<u32>) -> u32 {
    gap.unwrap_or(if density == "compact" { 4 } else { 12 })
}

/// Desktop `toastDurationMs`: Long doubles, "Until I close them" removes the countdown (0); a
/// pop-up that never had one is untouched.
pub fn toast_duration_ms(base_ms: u64, pref: &str) -> u64 {
    if base_ms == 0 { return 0; }
    match pref { "long" => base_ms * 2, "sticky" => 0, _ => base_ms }
}

/// Desktop `hourCycleFor`, with "auto" answered by the phone's own 12 / 24-hour setting.
pub fn uses_24_hour(pref: &str, system_24h: bool) -> bool {
    match pref { "12h" => false, "24h" => true, _ => system_24h }
}

// ── motion ───────────────────────────────────────────────────────────────────────────────────

pub const REDUCE_MODES: [&str; 3] = ["system", "on", "off"];
pub const IMAGE_MODES: [&str; 3] = ["always", "hover", "never"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionPrefs {
    pub reduce: String,
    /// None until the person chooses (GIFs then follow the legacy autoplay switch).
    pub images: Option<String>,
    pub effects: bool,
}

impl Default for MotionPrefs {
    fn default() -> Self { MotionPrefs { reduce: "system".into(), images: None, effects: true } }
}

/// Desktop `parseMotionPrefs`: per-field fallback, never fails.
pub fn parse_motion_prefs(raw: Option<&str>) -> MotionPrefs {
    let v: Map<String, Value> = raw.and_then(|s| serde_json::from_str::<Value>(s).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let pick = |k: &str, allowed: &[&str]| v.get(k).and_then(Value::as_str).filter(|s| allowed.contains(s)).map(str::to_string);
    MotionPrefs {
        reduce: pick("reduce", &REDUCE_MODES).unwrap_or_else(|| "system".into()),
        images: pick("images", &IMAGE_MODES),
        effects: v.get("effects").and_then(Value::as_bool).unwrap_or(true),
    }
}

/// Desktop `persist`: `{reduce, effects}` plus `images` once chosen — byte-for-byte what desktop writes.
pub fn motion_prefs_json(p: &MotionPrefs) -> String {
    let mut o = Map::new();
    o.insert("reduce".into(), json!(if REDUCE_MODES.contains(&p.reduce.as_str()) { p.reduce.as_str() } else { "system" }));
    o.insert("effects".into(), json!(p.effects));
    if let Some(i) = p.images.as_deref().filter(|i| IMAGE_MODES.contains(i)) { o.insert("images".into(), json!(i)); }
    Value::Object(o).to_string()
}

/// Effective reduced motion on a PHONE. Desktop lets "Allow full motion" override the OS; a phone
/// never fights the OS: when "Remove animations" / "Reduce Motion" is on, motion is reduced whatever
/// the in-app choice ("Always reduce" can still add it when the OS allows motion).
pub fn effective_reduced_motion(mode: &str, os_reduced: bool) -> bool {
    os_reduced || mode == "on"
}

/// Desktop `effectiveImageMode`: an explicit choice wins; otherwise GIFs follow the legacy autoplay
/// switch (off = "hover") and everything else plays. Reduced motion turns "always" into "hover".
pub fn effective_image_mode(stored: Option<&str>, category: &str, legacy_autoplay_gifs: bool, reduced: bool) -> String {
    let base = match stored.filter(|s| IMAGE_MODES.contains(s)) {
        Some(s) => s,
        None if category == "gif" && !legacy_autoplay_gifs => "hover",
        None => "always",
    };
    if reduced && base == "always" { "hover".into() } else { base.into() }
}

/// Celebrations and effects: drawn as a still end state when motion is reduced or effects are off.
pub fn celebration_reduced(reduced: bool, effects: bool) -> bool { reduced || !effects }

// ── validation for writes ────────────────────────────────────────────────────────────────────

/// Whether `value` may be stored under `key` (one of [`account_keys`] or [`UI_SCALE_KEY`]). The apps
/// write through this so a bad value never reaches the store.
pub fn valid(key: &str, value: &str) -> bool {
    if let Some(r) = READABILITY.iter().find(|r| r.1 == key) { return r.2.contains(&value); }
    match key {
        MSG_TEXT_KEY => parse_message_text_px(Some(value)).to_string() == value,
        GROUP_GAP_KEY => parse_group_gap(Some(value)).map(|n| n.to_string()) == Some(value.to_string()),
        UI_SCALE_KEY => UI_SCALE_STEPS.iter().any(|s| s.to_string() == value),
        MOTION_KEY => serde_json::from_str::<Value>(value).map(|v| v.is_object()).unwrap_or(false),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_text_parse_matches_desktop() {
        assert_eq!(parse_message_text_px(None), 15);
        assert_eq!(parse_message_text_px(Some("18")), 18);
        assert_eq!(parse_message_text_px(Some("24")), 24);
        assert_eq!(parse_message_text_px(Some("17")), 15); // not a step
        assert_eq!(parse_message_text_px(Some("018")), 15); // desktop: exactly two digits
        assert_eq!(parse_message_text_px(Some("9")), 15);
        assert_eq!(parse_message_text_px(Some(" 18")), 15);
    }

    #[test]
    fn message_text_factor_multiplies_os_scale_within_bounds() {
        assert_eq!(message_text_factor(15, 1.0), 1.0);
        assert!((message_text_factor(24, 1.0) - 1.6).abs() < 1e-6);
        assert!((message_text_factor(12, 2.0) - 0.8).abs() < 1e-6, "a smaller pick always applies");
        // OS 2.0 x 1.6 would be 3.2: held to 2.6 combined.
        assert!((message_text_factor(24, 2.0) - 1.3).abs() < 1e-6);
        // OS already past the cap: the OS size, never smaller than it.
        assert_eq!(message_text_factor(24, 3.0), 1.0);
        assert_eq!(message_text_factor(17, 1.0), 1.0, "not a step = default");
        assert!((message_text_factor(18, f32::NAN) - 1.2).abs() < 1e-6);
    }

    #[test]
    fn ui_scale_is_held_to_the_screen() {
        assert_eq!(ui_scale_max(360.0, 640.0), 110); // 360/1.1 = 327 ≥ 320; 360/1.25 = 288
        assert_eq!(ui_scale_max(412.0, 915.0), 125);
        assert_eq!(ui_scale_max(800.0, 1280.0), 200); // tablet
        assert_eq!(ui_scale_max(640.0, 360.0), 110, "landscape uses the short side");
        assert_eq!(ui_scale_max(300.0, 500.0), 100, "100 % is always allowed");
        assert_eq!(effective_ui_scale(150, 110), 110);
        assert_eq!(effective_ui_scale(80, 110), 80);
        assert_eq!(effective_ui_scale(105, 200), 100);
        assert_eq!(parse_ui_scale(Some("125")), 125);
        assert_eq!(parse_ui_scale(Some("120")), 100);
        assert_eq!(parse_ui_scale(None), 100);
    }

    #[test]
    fn readability_parse_and_defaults() {
        assert_eq!(parse_readability("density", None), "cozy");
        assert_eq!(parse_readability("density", Some("compact")), "compact");
        assert_eq!(parse_readability("font", Some("comic")), "default");
        assert_eq!(parse_readability("time", Some("24h")), "24h");
        assert_eq!(parse_readability("toast", Some("sticky")), "sticky");
        assert_eq!(parse_readability("nope", Some("x")), "");
        assert_eq!(account_keys().len(), 11);
    }

    #[test]
    fn group_gap_parse_and_effective() {
        assert_eq!(parse_group_gap(None), None);
        assert_eq!(parse_group_gap(Some("0")), Some(0));
        assert_eq!(parse_group_gap(Some("24")), Some(24));
        assert_eq!(parse_group_gap(Some("25")), None);
        assert_eq!(parse_group_gap(Some("-1")), None);
        assert_eq!(parse_group_gap(Some("100")), None);
        assert_eq!(effective_group_gap("cozy", None), 12);
        assert_eq!(effective_group_gap("compact", None), 4);
        assert_eq!(effective_group_gap("compact", Some(20)), 20);
    }

    #[test]
    fn toast_and_time() {
        assert_eq!(toast_duration_ms(4000, "normal"), 4000);
        assert_eq!(toast_duration_ms(4000, "long"), 8000);
        assert_eq!(toast_duration_ms(4000, "sticky"), 0);
        assert_eq!(toast_duration_ms(0, "long"), 0);
        assert!(uses_24_hour("auto", true));
        assert!(!uses_24_hour("auto", false));
        assert!(!uses_24_hour("12h", true));
        assert!(uses_24_hour("24h", false));
    }

    #[test]
    fn motion_prefs_round_trip_in_desktops_format() {
        let d = parse_motion_prefs(None);
        assert_eq!(d, MotionPrefs::default());
        let v: Value = serde_json::from_str(&motion_prefs_json(&d)).unwrap();
        assert_eq!(v, json!({ "reduce": "system", "effects": true }), "no `images` until chosen (desktop persist)");
        let p = parse_motion_prefs(Some(r#"{"reduce":"on","images":"never","effects":false}"#));
        assert_eq!(p, MotionPrefs { reduce: "on".into(), images: Some("never".into()), effects: false });
        assert_eq!(parse_motion_prefs(Some(&motion_prefs_json(&p))), p);
        // Per-field fallback.
        let bad = parse_motion_prefs(Some(r#"{"reduce":"maybe","images":3,"effects":"no"}"#));
        assert_eq!(bad, MotionPrefs::default());
        assert_eq!(parse_motion_prefs(Some("[1,2]")), MotionPrefs::default());
        assert_eq!(parse_motion_prefs(Some("not json")), MotionPrefs::default());
    }

    #[test]
    fn the_os_always_wins_on_a_phone() {
        assert!(!effective_reduced_motion("system", false));
        assert!(effective_reduced_motion("system", true));
        assert!(effective_reduced_motion("on", false));
        assert!(effective_reduced_motion("off", true), "Allow full motion never overrides the OS on a phone");
        assert!(!effective_reduced_motion("off", false));
    }

    #[test]
    fn image_mode_matches_desktop() {
        assert_eq!(effective_image_mode(None, "gif", true, false), "always");
        assert_eq!(effective_image_mode(None, "gif", false, false), "hover", "legacy autoplay off");
        assert_eq!(effective_image_mode(None, "emoji", false, false), "always", "legacy switch is GIFs only");
        assert_eq!(effective_image_mode(Some("never"), "avatar", true, false), "never");
        assert_eq!(effective_image_mode(None, "emoji", true, true), "hover", "reduced: always -> hover");
        assert_eq!(effective_image_mode(Some("never"), "gif", true, true), "never");
        assert_eq!(effective_image_mode(Some("bogus"), "gif", true, false), "always");
        assert!(celebration_reduced(false, false));
        assert!(celebration_reduced(true, true));
        assert!(!celebration_reduced(false, true));
    }

    #[test]
    fn writes_are_validated() {
        assert!(valid("cipherline_a11y_font", "lexend"));
        assert!(!valid("cipherline_a11y_font", "papyrus"));
        assert!(valid(MSG_TEXT_KEY, "20"));
        assert!(!valid(MSG_TEXT_KEY, "21"));
        assert!(valid(GROUP_GAP_KEY, "0"));
        assert!(!valid(GROUP_GAP_KEY, "00"), "stored canonically");
        assert!(valid(UI_SCALE_KEY, "175"));
        assert!(!valid(UI_SCALE_KEY, "105"));
        assert!(valid(MOTION_KEY, r#"{"reduce":"on"}"#));
        assert!(!valid(MOTION_KEY, "[]"));
        assert!(!valid("something_else", "1"));
    }
}
