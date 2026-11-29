//! Accessibility preferences across the FFI (core `cl_sync::a11y`): the stored choices in one
//! record (validated, defaults applied — desktop's keys and formats), a validated write, and the
//! pure rules both apps share (OS-aware motion, the message text factor, the interface size limit,
//! pop-up duration, the clock). The apps only add what the OS knows.
use super::ClEngine;
use cl_sync::a11y as a;

/// Everything Settings → Accessibility stores for the account, parsed (unknown values = defaults).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct A11yPrefsFfi {
    /// Message text size in desktop px (12, 13, 14, 15, 16, 18, 20, 24).
    pub msg_text_px: u32,
    /// `cozy` | `compact`.
    pub density: String,
    /// `default` | `atkinson` | `lexend` | `opendyslexic`.
    pub font: String,
    /// `normal` | `relaxed`.
    pub leading: String,
    /// `normal` | `wide`.
    pub tracking: String,
    /// Always show the focus outline.
    pub focus_always: bool,
    /// Underline links in messages.
    pub underline_links: bool,
    /// `auto` | `12h` | `24h`.
    pub time_format: String,
    /// `normal` | `long` | `sticky`.
    pub toast: String,
    /// Space between message groups in dp; None = the density's own.
    pub group_gap: Option<u32>,
    /// The gap in effect (Cozy 12, Compact 4, or the chosen one).
    pub group_gap_effective: u32,
    /// Reduce motion: `system` | `on` | `off`.
    pub reduce_motion: String,
    /// Animated images: `always` | `hover` | `never`, or None = not chosen yet (GIFs follow the
    /// legacy "Automatically play GIFs").
    pub animated_images: Option<String>,
    /// Celebrations and effects.
    pub effects: bool,
}

pub(crate) fn read_prefs(get: impl Fn(&str) -> Option<String>) -> A11yPrefsFfi {
    let r = |id: &str| a::parse_readability(id, get(a::READABILITY.iter().find(|x| x.0 == id).map(|x| x.1).unwrap_or("")).as_deref());
    let density = r("density");
    let gap = a::parse_group_gap(get(a::GROUP_GAP_KEY).as_deref());
    let m = a::parse_motion_prefs(get(a::MOTION_KEY).as_deref());
    A11yPrefsFfi {
        msg_text_px: a::parse_message_text_px(get(a::MSG_TEXT_KEY).as_deref()),
        group_gap_effective: a::effective_group_gap(&density, gap),
        density,
        font: r("font"),
        leading: r("leading"),
        tracking: r("tracking"),
        focus_always: r("focus") == "on",
        underline_links: r("links") == "on",
        time_format: r("time"),
        toast: r("toast"),
        group_gap: gap,
        reduce_motion: m.reduce,
        animated_images: m.images,
        effects: m.effects,
    }
}

#[uniffi::export]
impl ClEngine {
    /// The account's accessibility choices (signed out / unreadable store: desktop's defaults).
    pub fn a11y_prefs(&self) -> A11yPrefsFfi {
        read_prefs(|k| self.engine.setting(k))
    }

    /// Store one accessibility value under desktop's key (`None` = back to the default). Returns
    /// false — and stores nothing — for an unknown key or a value desktop would not accept.
    pub fn set_a11y_setting(&self, key: String, value: Option<String>) -> bool {
        if !a::account_keys().contains(&key.as_str()) { return false; }
        if let Some(v) = value.as_deref() { if !a::valid(&key, v) { return false; } }
        self.engine.set_setting(&key, value.as_deref()).is_ok()
    }

    /// Motion & effects are ONE desktop JSON object; this rewrites it with one field changed (the
    /// others kept), in desktop's exact shape. `field`: `reduce` | `images` | `effects`.
    pub fn set_a11y_motion(&self, field: String, value: String) -> bool {
        let mut m = a::parse_motion_prefs(self.engine.setting(a::MOTION_KEY).as_deref());
        match field.as_str() {
            "reduce" if a::REDUCE_MODES.contains(&value.as_str()) => m.reduce = value,
            "images" if a::IMAGE_MODES.contains(&value.as_str()) => m.images = Some(value),
            "effects" if value == "true" || value == "false" => m.effects = value == "true",
            _ => return false,
        }
        self.engine.set_setting(a::MOTION_KEY, Some(&a::motion_prefs_json(&m))).is_ok()
    }
}

/// Reduced motion on a phone: the OS setting always wins; "Always reduce" adds it.
#[uniffi::export]
pub fn a11y_effective_reduced_motion(mode: String, os_reduced: bool) -> bool {
    a::effective_reduced_motion(&mode, os_reduced)
}

/// `always` | `hover` | `never` for a surface (`gif` | `emoji` | `avatar`).
#[uniffi::export]
pub fn a11y_image_mode(stored: Option<String>, category: String, legacy_autoplay_gifs: bool, reduced: bool) -> String {
    a::effective_image_mode(stored.as_deref(), &category, legacy_autoplay_gifs, reduced)
}

/// Conversation text multiplier on top of the OS font scale (held to 2.6x combined).
#[uniffi::export]
pub fn a11y_message_text_factor(px: u32, os_font_scale: f32) -> f32 {
    a::message_text_factor(px, os_font_scale)
}

/// The largest interface size (percent step) this screen can lay out (dp at 100 %).
#[uniffi::export]
pub fn a11y_ui_scale_max(width_dp: f32, height_dp: f32) -> u32 {
    a::ui_scale_max(width_dp, height_dp)
}

/// The stored interface size (a percent string, device-level) parsed and held to `max`.
#[uniffi::export]
pub fn a11y_ui_scale_effective(stored: Option<String>, max: u32) -> u32 {
    a::effective_ui_scale(a::parse_ui_scale(stored.as_deref()), max)
}

#[uniffi::export]
pub fn a11y_ui_scale_steps() -> Vec<u32> {
    a::UI_SCALE_STEPS.to_vec()
}

#[uniffi::export]
pub fn a11y_message_text_steps() -> Vec<u32> {
    a::MESSAGE_TEXT_STEPS.to_vec()
}

/// How long a pop-up stays (0 = until closed).
#[uniffi::export]
pub fn a11y_toast_duration_ms(base_ms: u64, pref: String) -> u64 {
    a::toast_duration_ms(base_ms, &pref)
}

#[uniffi::export]
pub fn a11y_uses_24_hour(pref: String, system_24h: bool) -> bool {
    a::uses_24_hour(&pref, system_24h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn read_prefs_applies_desktop_defaults_and_validation() {
        let empty: HashMap<String, String> = HashMap::new();
        let d = read_prefs(|k| empty.get(k).cloned());
        assert_eq!(d.msg_text_px, 15);
        assert_eq!(d.density, "cozy");
        assert_eq!(d.group_gap_effective, 12);
        assert_eq!(d.reduce_motion, "system");
        assert_eq!(d.animated_images, None);
        assert!(d.effects && !d.focus_always && !d.underline_links);

        let mut s = HashMap::new();
        s.insert("cipherline_a11y_density".to_string(), "compact".to_string());
        s.insert("cipherline_a11y_links".to_string(), "on".to_string());
        s.insert("cipherline_a11y_font".to_string(), "wingdings".to_string());
        s.insert("cipherline_msg_text_px".to_string(), "20".to_string());
        s.insert("cipherline_motion_prefs".to_string(), r#"{"reduce":"on","images":"hover","effects":false}"#.to_string());
        let p = read_prefs(|k| s.get(k).cloned());
        assert_eq!(p.density, "compact");
        assert_eq!(p.group_gap_effective, 4);
        assert!(p.underline_links);
        assert_eq!(p.font, "default");
        assert_eq!(p.msg_text_px, 20);
        assert_eq!(p.reduce_motion, "on");
        assert_eq!(p.animated_images.as_deref(), Some("hover"));
        assert!(!p.effects);
    }
}
