//! Settings in a backup (BK-04) — desktop `backupRegistry.ts` `KV_RULES` and the vault's structured
//! fields, mapped to this app's flat `setting:<key>` / `pref:<key>` store.
//!
//! Desktop keeps most settings as ONE JSON blob per pane under a `kv` key (`{uid}` stands for the
//! account); a phone-written backup therefore carries desktop-shaped blobs, so a desktop restore
//! gets real settings back, and a desktop-written backup lands on the phone's own settings.
//! Fields the phone has no setting for are kept verbatim in a PASSTHROUGH copy of the whole blob and
//! written back out on the next backup, so a desktop → phone → desktop round trip loses nothing.
//!
//! Mapped:
//! | desktop (kv key / vault field)                       | native                                      |
//! |------------------------------------------------------|---------------------------------------------|
//! | `cipherline_notif_global_prefs_{uid}` (NotificationPrefs) | `notif.*` (see `NOTIF`)                |
//! | `cipherline_privacy_settings`                        | `privacy.*`, `pref:read_receipts` / `allow_friend_requests` / `show_mobile_presence` |
//! | `cipherline_gif_settings`                            | `appearance.autoplay_gifs`, `privacy.klipy_enabled` |
//! | `voiceSettings` (vault field)                        | `voice.*` (device ids excluded: per device) |
//! | Accessibility: `cipherline_msg_text_px`, `cipherline_a11y_*`, `cipherline_motion_prefs` | the same keys, verbatim (validated, `a11y.rs`) |
//! | `cipherline_ambient_motion` / `cipherline_seasonal_effects` ('1'/'0') | `appearance.ambient_motion` / `appearance.seasonal_effects` |
//! | `cipherline_explicit_blur_settings` (explicit images: mode / level / action) | the same key, normalised (`explicit.rs`) |
//!
//! No native equivalent, kept as passthrough only: sound categories / groups / custom sounds,
//! `flash_taskbar`, `when_in_game`, `nsfwContentEnabled`, `klipyNoticeDismissed`, EQ band layout,
//! `voiceGateThreshold/Auto`, PTT key, device labels. Desktop keys never mapped at all (no
//! corresponding native feature yet): per-conversation / per-server / per-channel notification prefs,
//! home pins, audio device profiles, server rail order + layout, collapsed categories, ignored
//! members, onboarding / checklist / nudge flags, screen-lock verifier, layout ratios, per-participant
//! volumes, speaker device, master speaker volume. Excluded by desktop
//! itself and by us: safety-number pins, warnings, own-device ledger, retention overrides, backup
//! config, anything in SecureStore (identity, prekeys, channel keys, OAuth, backup passphrase).
use serde_json::{json, Map, Value};

pub const NOTIF_KEY: &str = "cipherline_notif_global_prefs_{uid}";
pub const PRIVACY_KEY: &str = "cipherline_privacy_settings";
pub const GIF_KEY: &str = "cipherline_gif_settings";

/// Native reads.
pub trait Native {
    fn setting(&self, key: &str) -> Option<String>;
    fn pref(&self, key: &str) -> bool;
    /// Original desktop blob kept at the last restore (verbatim), if any.
    fn passthrough(&self, kv_key: &str) -> Option<Value>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Write {
    Setting(String, String),
    Pref(String, bool),
    /// The desktop blob / field exactly as restored, for the next export.
    Passthrough(String, Value),
}

fn b(n: &dyn Native, k: &str, def: bool) -> bool {
    n.setting(k).and_then(|v| v.parse().ok()).unwrap_or(def)
}
fn num(n: &dyn Native, k: &str, def: f64) -> f64 {
    n.setting(k).and_then(|v| v.parse().ok()).unwrap_or(def)
}
fn s(n: &dyn Native, k: &str, def: &str) -> String {
    n.setting(k).unwrap_or_else(|| def.to_owned())
}
fn put_b(out: &mut Vec<Write>, k: &str, v: Option<&Value>) {
    if let Some(Value::Bool(x)) = v {
        out.push(Write::Setting(k.into(), x.to_string()));
    }
}
fn put_n(out: &mut Vec<Write>, k: &str, v: Option<&Value>, scale: f64) {
    if let Some(x) = v.and_then(Value::as_f64).filter(|f| f.is_finite()) {
        out.push(Write::Setting(k.into(), format!("{}", (x * scale * 1000.0).round() / 1000.0)));
    }
}
fn put_s(out: &mut Vec<Write>, k: &str, v: Option<&Value>) {
    if let Some(Value::String(x)) = v {
        out.push(Write::Setting(k.into(), x.clone()));
    }
}
fn num_json(x: f64) -> Value {
    if x.fract() == 0.0 { json!(x as i64) } else { json!(x) }
}

fn base(n: &dyn Native, kv_key: &str) -> Map<String, Value> {
    match n.passthrough(kv_key) {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// `kv` entries (portable keys, JSON-string values) and the `voiceSettings` vault field.
pub fn export(n: &dyn Native) -> (Map<String, Value>, Value) {
    let mut kv = Map::new();

    // Notifications — NotificationPrefs.
    let mut p = base(n, NOTIF_KEY);
    let keywords: Vec<Value> = s(n, "notif.keywords", "").split('\n').map(str::trim).filter(|k| !k.is_empty()).map(|k| json!(k)).collect();
    let days: Vec<Value> = s(n, "notif.dnd_days", "0123456").chars().filter_map(|c| c.to_digit(10)).map(|d| json!(d)).collect();
    let mut sched = p.get("dnd_schedule").and_then(Value::as_object).cloned().unwrap_or_default();
    sched.insert("enabled".into(), b(n, "notif.dnd_schedule_enabled", false).into());
    sched.insert("start_minute".into(), num_json(num(n, "notif.dnd_start", 1320.0)));
    sched.insert("end_minute".into(), num_json(num(n, "notif.dnd_end", 480.0)));
    sched.insert("days".into(), Value::Array(days));
    let mut auto = p.get("dnd_auto").and_then(Value::as_object).cloned().unwrap_or_default();
    auto.insert("when_in_call".into(), b(n, "notif.dnd_when_in_call", false).into());
    auto.insert("when_screensharing".into(), b(n, "notif.dnd_when_screensharing", true).into());
    auto.entry("when_in_game").or_insert(false.into());
    auto.entry("when_status_dnd").or_insert(true.into());
    auto.insert("when_status_away".into(), b(n, "notif.dnd_when_status_away", false).into());
    p.insert("desktop_notifications_enabled".into(), b(n, "notif.enabled", true).into());
    p.insert("sounds_enabled".into(), b(n, "notif.sounds_enabled", true).into());
    p.insert("master_volume".into(), json!(num(n, "notif.master_volume", 80.0) / 100.0));
    p.insert("show_preview".into(), s(n, "notif.show_preview", "full").into());
    p.insert("show_sender_avatar".into(), b(n, "notif.show_sender_avatar", true).into());
    p.insert("quick_reply_enabled".into(), b(n, "notif.quick_reply_enabled", true).into());
    p.insert("keywords".into(), Value::Array(keywords));
    p.insert("dnd_manual".into(), b(n, "notif.dnd_manual", false).into());
    p.insert("dnd_schedule".into(), Value::Object(sched));
    p.insert("dnd_auto".into(), Value::Object(auto));
    p.insert("dnd_let_mentions_through".into(), b(n, "notif.dnd_let_mentions_through", false).into());
    p.insert("suppress_when_active_conv".into(), b(n, "notif.suppress_when_active_conv", true).into());
    p.insert("suppress_when_window_focused".into(), b(n, "notif.suppress_when_app_open", true).into());
    p.insert("show_badge_count".into(), b(n, "notif.show_badge_count", true).into());
    p.insert("badge_only_mentions".into(), b(n, "notif.badge_only_mentions", false).into());
    p.insert("badge_includes_muted".into(), b(n, "notif.badge_includes_muted", false).into());
    if let Ok(m) = s(n, "notif.idle_timeout_minutes", "5").parse::<i64>() {
        p.insert("idle_timeout_minutes".into(), json!(m));
    }
    kv.insert(NOTIF_KEY.into(), Value::String(Value::Object(p).to_string()));

    // Privacy.
    let mut pv = base(n, PRIVACY_KEY);
    pv.insert("screenCaptureProtection".into(), b(n, "privacy.screen_capture_protection", false).into());
    pv.insert("showReadReceipts".into(), n.pref("read_receipts").into());
    pv.insert("showTypingIndicators".into(), b(n, "privacy.typing_indicators", true).into());
    pv.entry("nsfwContentEnabled").or_insert(false.into());
    pv.insert("allowFriendRequests".into(), n.pref("allow_friend_requests").into());
    pv.insert("imageAutoLoad".into(), s(n, "privacy.image_auto_load", "known").into());
    pv.insert("showMobilePresence".into(), n.pref("show_mobile_presence").into());
    // "Generate link previews" (default on): this phone's setting rides the same blob as desktop's `generateLinkPreviews`.
    pv.insert("generateLinkPreviews".into(), b(n, "privacy.generate_link_previews", true).into());
    // "Show embeds" (desktop showEmbeds, default on): a portable privacy preference, backed up like desktop.
    pv.insert("showEmbeds".into(), b(n, crate::link_embed_media::SHOW_EMBEDS_KEY, true).into());
    kv.insert(PRIVACY_KEY.into(), Value::String(Value::Object(pv).to_string()));

    // GIF picker prefs.
    let mut g = base(n, GIF_KEY);
    g.insert("autoPlayGifs".into(), b(n, "appearance.autoplay_gifs", true).into());
    g.insert("klipyEnabled".into(), b(n, "privacy.klipy_enabled", false).into());
    g.entry("klipyNoticeDismissed").or_insert(false.into());
    kv.insert(GIF_KEY.into(), Value::String(Value::Object(g).to_string()));

    // Accessibility (desktop stores each as its own plain string under the same key; see `a11y.rs`).
    // Only a set, valid value goes out — an unset one is desktop's default on both sides.
    for k in crate::a11y::account_keys() {
        if let Some(v) = n.setting(k).filter(|v| crate::a11y::valid(k, v)) {
            kv.insert(k.into(), Value::String(v));
        }
    }
    // Home ambience / Marine snow: desktop '1' / '0', the phone "true" / "false".
    for (d, nk) in [(crate::a11y::AMBIENT_DESKTOP_KEY, crate::a11y::AMBIENT_NATIVE_KEY), (crate::a11y::SEASONAL_DESKTOP_KEY, crate::a11y::SEASONAL_NATIVE_KEY)] {
        if let Some(on) = n.setting(nk).and_then(|v| v.parse::<bool>().ok()) {
            kv.insert(d.into(), Value::String(if on { "1" } else { "0" }.into()));
        }
    }

    // Leaving-Cipherline link warning: desktop's two per-account records, byte-for-byte what desktop writes.
    // Only a set setting goes out (unset = desktop's default on both sides).
    if let Some(raw) = n.setting("privacy.trusted_link_domains") {
        let list = crate::leave_link::parse_trusted(Some(&raw));
        kv.insert(crate::leave_link::TRUSTED_KV_KEY.into(), Value::String(crate::leave_link::trusted_json(&list)));
    }
    if let Some(raw) = n.setting("privacy.link_warning") {
        let p = crate::leave_link::parse_prefs(Some(&raw));
        kv.insert(crate::leave_link::PREFS_KV_KEY.into(), Value::String(crate::leave_link::prefs_json(p)));
    }

    // Explicit images (desktop `cipherline_explicit_blur_settings`, INCLUDED in backups): only a record the person made goes out
    // (no record = the baseline on both sides), normalised through the same parser desktop uses.
    if let Some(raw) = n.setting(crate::explicit::SETTINGS_KEY) {
        kv.insert(crate::explicit::SETTINGS_KEY.into(), Value::String(crate::explicit::settings_json(&crate::explicit::parse_settings(Some(&raw)))));
    }

    // voiceSettings.
    let mut v = base(n, "voiceSettings");
    let mode = s(n, "voice.noise_suppression_mode", "light");
    v.insert("noiseSuppression".into(), (mode != "off").into());
    v.insert("noiseSuppressionMode".into(), (if mode == "strong" { "strong" } else { "light" }).into());
    v.insert("echoCancellation".into(), b(n, "voice.echo_cancellation", false).into());
    v.insert("volumeNormalization".into(), b(n, "voice.volume_normalization", true).into());
    v.insert("normalizeIncomingVolume".into(), b(n, "voice.normalize_incoming_volume", true).into());
    v.insert("voiceGate".into(), b(n, "voice.voice_gate", true).into());
    // The engine's manual noise gate (desktop voiceGateManual / voiceGateManualDb): off by default, -80..-20 dBFS, default -55.
    v.insert("voiceGateManual".into(), b(n, "voice.voice_gate_manual", false).into());
    v.insert("voiceGateManualDb".into(), num_json(num(n, "voice.voice_gate_manual_db", -55.0).round().clamp(-80.0, -20.0)));
    v.insert("pushToTalk".into(), b(n, "voice.push_to_talk", false).into());
    v.insert("micVolume".into(), num_json(num(n, "voice.mic_volume", 100.0)));
    v.insert("speakerVolume".into(), num_json(num(n, "voice.speaker_volume", 100.0)));
    v.insert("eqEnabled".into(), b(n, "voice.eq_enabled", false).into());
    v.insert("cameraBrightness".into(), num_json(num(n, "voice.camera_brightness", 100.0)));
    v.insert("cameraContrast".into(), num_json(num(n, "voice.camera_contrast", 100.0)));
    v.insert("cameraSaturation".into(), num_json(num(n, "voice.camera_saturation", 100.0)));
    for k in ["micDeviceId", "speakerDeviceId", "cameraDeviceId"] {
        v.entry(k).or_insert("".into());
    }
    (kv, Value::Object(v))
}

fn parse_blob(v: &Value) -> Option<Map<String, Value>> {
    match v {
        Value::String(s) => serde_json::from_str::<Value>(s).ok()?.as_object().cloned(),
        Value::Object(o) => Some(o.clone()),
        _ => None,
    }
}

/// What restoring `kv` + `voiceSettings` writes. Only fields a blob actually carries are written
/// (a partial blob never resets the rest to defaults). Device-bound values are never imported.
pub fn import(kv: &Map<String, Value>, voice: Option<&Value>) -> Vec<Write> {
    let mut out = Vec::new();
    if let Some(p) = kv.get(NOTIF_KEY).and_then(parse_blob) {
        put_b(&mut out, "notif.enabled", p.get("desktop_notifications_enabled"));
        put_b(&mut out, "notif.sounds_enabled", p.get("sounds_enabled"));
        put_n(&mut out, "notif.master_volume", p.get("master_volume"), 100.0);
        if let Some(Value::String(m)) = p.get("show_preview").filter(|v| matches!(v.as_str(), Some("full" | "sender_only" | "hidden"))) {
            out.push(Write::Setting("notif.show_preview".into(), m.clone()));
        }
        put_b(&mut out, "notif.show_sender_avatar", p.get("show_sender_avatar"));
        put_b(&mut out, "notif.quick_reply_enabled", p.get("quick_reply_enabled"));
        if let Some(Value::Array(k)) = p.get("keywords") {
            let words: Vec<&str> = k.iter().filter_map(Value::as_str).map(str::trim).filter(|w| !w.is_empty()).collect();
            out.push(Write::Setting("notif.keywords".into(), words.join("\n")));
        }
        put_b(&mut out, "notif.dnd_manual", p.get("dnd_manual"));
        if let Some(Value::Object(sc)) = p.get("dnd_schedule") {
            put_b(&mut out, "notif.dnd_schedule_enabled", sc.get("enabled"));
            put_n(&mut out, "notif.dnd_start", sc.get("start_minute"), 1.0);
            put_n(&mut out, "notif.dnd_end", sc.get("end_minute"), 1.0);
            if let Some(Value::Array(d)) = sc.get("days") {
                let days: String = d.iter().filter_map(Value::as_u64).filter(|d| *d < 7).map(|d| char::from(b'0' + d as u8)).collect();
                out.push(Write::Setting("notif.dnd_days".into(), days));
            }
        }
        if let Some(Value::Object(a)) = p.get("dnd_auto") {
            put_b(&mut out, "notif.dnd_when_in_call", a.get("when_in_call"));
            put_b(&mut out, "notif.dnd_when_screensharing", a.get("when_screensharing"));
            put_b(&mut out, "notif.dnd_when_status_away", a.get("when_status_away"));
        }
        put_b(&mut out, "notif.dnd_let_mentions_through", p.get("dnd_let_mentions_through"));
        put_b(&mut out, "notif.suppress_when_active_conv", p.get("suppress_when_active_conv"));
        put_b(&mut out, "notif.suppress_when_app_open", p.get("suppress_when_window_focused"));
        put_b(&mut out, "notif.show_badge_count", p.get("show_badge_count"));
        put_b(&mut out, "notif.badge_only_mentions", p.get("badge_only_mentions"));
        put_b(&mut out, "notif.badge_includes_muted", p.get("badge_includes_muted"));
        if let Some(m) = p.get("idle_timeout_minutes").and_then(Value::as_i64).filter(|m| [1, 2, 5, 10, 15, 30].contains(m)) {
            out.push(Write::Setting("notif.idle_timeout_minutes".into(), m.to_string()));
        }
        out.push(Write::Passthrough(NOTIF_KEY.into(), Value::Object(p)));
    }
    if let Some(p) = kv.get(PRIVACY_KEY).and_then(parse_blob) {
        put_b(&mut out, "privacy.screen_capture_protection", p.get("screenCaptureProtection"));
        if let Some(Value::Bool(x)) = p.get("showReadReceipts") { out.push(Write::Pref("read_receipts".into(), *x)); }
        put_b(&mut out, "privacy.typing_indicators", p.get("showTypingIndicators"));
        if let Some(Value::Bool(x)) = p.get("allowFriendRequests") { out.push(Write::Pref("allow_friend_requests".into(), *x)); }
        if let Some(Value::String(m)) = p.get("imageAutoLoad").filter(|v| matches!(v.as_str(), Some("always" | "known" | "never"))) {
            out.push(Write::Setting("privacy.image_auto_load".into(), m.clone()));
        }
        if let Some(Value::Bool(x)) = p.get("showMobilePresence") { out.push(Write::Pref("show_mobile_presence".into(), *x)); }
        put_b(&mut out, "privacy.generate_link_previews", p.get("generateLinkPreviews"));
        put_b(&mut out, crate::link_embed_media::SHOW_EMBEDS_KEY, p.get("showEmbeds"));
        out.push(Write::Passthrough(PRIVACY_KEY.into(), Value::Object(p)));
    }
    if let Some(p) = kv.get(GIF_KEY).and_then(parse_blob) {
        put_b(&mut out, "appearance.autoplay_gifs", p.get("autoPlayGifs"));
        put_b(&mut out, "privacy.klipy_enabled", p.get("klipyEnabled"));
        out.push(Write::Passthrough(GIF_KEY.into(), Value::Object(p)));
    }
    for k in crate::a11y::account_keys() {
        if let Some(v) = kv.get(k).and_then(Value::as_str).filter(|v| crate::a11y::valid(k, v)) {
            out.push(Write::Setting(k.into(), v.to_string()));
        }
    }
    for (d, nk) in [(crate::a11y::AMBIENT_DESKTOP_KEY, crate::a11y::AMBIENT_NATIVE_KEY), (crate::a11y::SEASONAL_DESKTOP_KEY, crate::a11y::SEASONAL_NATIVE_KEY)] {
        if let Some(v) = kv.get(d).and_then(Value::as_str) {
            out.push(Write::Setting(nk.into(), (v != "0").to_string()));
        }
    }
    if let Some(t) = kv.get(crate::leave_link::TRUSTED_KV_KEY).and_then(Value::as_str).and_then(crate::leave_link::restore_trusted) {
        out.push(Write::Setting("privacy.trusted_link_domains".into(), t));
    }
    if let Some(t) = kv.get(crate::leave_link::PREFS_KV_KEY).and_then(Value::as_str).and_then(crate::leave_link::restore_prefs) {
        out.push(Write::Setting("privacy.link_warning".into(), t));
    }
    if let Some(raw) = kv.get(crate::explicit::SETTINGS_KEY).and_then(|v| parse_blob(v)) {
        out.push(Write::Setting(crate::explicit::SETTINGS_KEY.into(), crate::explicit::settings_json(&crate::explicit::parse_settings(Some(&Value::Object(raw).to_string())))));
    }
    if let Some(v) = voice.and_then(Value::as_object) {
        let ns = v.get("noiseSuppression").and_then(Value::as_bool);
        let mode = v.get("noiseSuppressionMode").and_then(Value::as_str).filter(|m| matches!(*m, "light" | "strong"));
        match (ns, mode) {
            (Some(false), _) => out.push(Write::Setting("voice.noise_suppression_mode".into(), "off".into())),
            (_, Some(m)) => out.push(Write::Setting("voice.noise_suppression_mode".into(), m.into())),
            _ => {}
        }
        put_b(&mut out, "voice.echo_cancellation", v.get("echoCancellation"));
        put_b(&mut out, "voice.volume_normalization", v.get("volumeNormalization"));
        put_b(&mut out, "voice.normalize_incoming_volume", v.get("normalizeIncomingVolume"));
        put_b(&mut out, "voice.voice_gate", v.get("voiceGate"));
        put_b(&mut out, "voice.voice_gate_manual", v.get("voiceGateManual"));
        if let Some(db) = v.get("voiceGateManualDb").and_then(Value::as_f64).filter(|f| f.is_finite()) {
            out.push(Write::Setting("voice.voice_gate_manual_db".into(), format!("{}", db.round().clamp(-80.0, -20.0))));
        }
        put_b(&mut out, "voice.push_to_talk", v.get("pushToTalk"));
        put_n(&mut out, "voice.mic_volume", v.get("micVolume"), 1.0);
        put_n(&mut out, "voice.speaker_volume", v.get("speakerVolume"), 1.0);
        put_b(&mut out, "voice.eq_enabled", v.get("eqEnabled"));
        put_n(&mut out, "voice.camera_brightness", v.get("cameraBrightness"), 1.0);
        put_n(&mut out, "voice.camera_contrast", v.get("cameraContrast"), 1.0);
        put_n(&mut out, "voice.camera_saturation", v.get("cameraSaturation"), 1.0);
        let _ = put_s; // device ids are per device: never imported
        out.push(Write::Passthrough("voiceSettings".into(), Value::Object(v.clone())));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake { s: HashMap<String, String>, pass: HashMap<String, Value> }
    impl Native for Fake {
        fn setting(&self, k: &str) -> Option<String> { self.s.get(k).cloned() }
        fn pref(&self, _: &str) -> bool { true }
        fn passthrough(&self, k: &str) -> Option<Value> { self.pass.get(k).cloned() }
    }

    fn apply(f: &mut Fake, w: Vec<Write>) {
        for x in w {
            match x {
                Write::Setting(k, v) => { f.s.insert(k, v); }
                Write::Passthrough(k, v) => { f.pass.insert(k, v); }
                Write::Pref(..) => {}
            }
        }
    }

    #[test]
    fn accessibility_keys_travel_verbatim_and_validated() {
        let mut kv = Map::new();
        kv.insert("cipherline_msg_text_px".into(), json!("20"));
        kv.insert("cipherline_a11y_font".into(), json!("opendyslexic"));
        kv.insert("cipherline_a11y_density".into(), json!("ultra"));   // unknown: ignored
        kv.insert("cipherline_a11y_group_gap".into(), json!("6"));
        kv.insert("cipherline_motion_prefs".into(), json!(r#"{"reduce":"on","effects":false,"images":"never"}"#));
        kv.insert("cipherline_ambient_motion".into(), json!("0"));
        kv.insert("cipherline_seasonal_effects".into(), json!("1"));
        let mut f = Fake::default();
        apply(&mut f, import(&kv, None));
        assert_eq!(f.s.get("cipherline_msg_text_px").map(String::as_str), Some("20"));
        assert_eq!(f.s.get("cipherline_a11y_font").map(String::as_str), Some("opendyslexic"));
        assert!(!f.s.contains_key("cipherline_a11y_density"));
        assert_eq!(f.s.get("cipherline_a11y_group_gap").map(String::as_str), Some("6"));
        assert_eq!(f.s.get("appearance.ambient_motion").map(String::as_str), Some("false"));
        assert_eq!(f.s.get("appearance.seasonal_effects").map(String::as_str), Some("true"));
        let (out, _) = export(&f);
        assert_eq!(out.get("cipherline_msg_text_px"), Some(&json!("20")));
        assert_eq!(out.get("cipherline_ambient_motion"), Some(&json!("0")));
        assert_eq!(out.get("cipherline_seasonal_effects"), Some(&json!("1")));
        assert!(!out.contains_key("cipherline_a11y_density"), "unset = desktop default, not written");
        let m = crate::a11y::parse_motion_prefs(out.get("cipherline_motion_prefs").and_then(Value::as_str));
        assert_eq!(m.reduce, "on");
        assert!(!m.effects);
    }

    #[test]
    fn explicit_image_settings_round_trip_like_desktop() {
        // Not set: nothing goes out (the baseline on both sides), nothing comes in.
        let f = Fake::default();
        assert!(!export(&f).0.contains_key(crate::explicit::SETTINGS_KEY));
        assert!(import(&Map::new(), None).iter().all(|w| !matches!(w, Write::Setting(k, _) if k == crate::explicit::SETTINGS_KEY)));
        // A desktop record (string-encoded, an older one without `action`) lands normalised; a bad field falls back.
        let mut kv = Map::new();
        kv.insert(crate::explicit::SETTINGS_KEY.into(), json!(r#"{"mode":"servers","blurProfileImages":true,"level":"standard","extra":1}"#));
        let mut f = Fake::default();
        apply(&mut f, import(&kv, None));
        let got = crate::explicit::parse_settings(f.s.get(crate::explicit::SETTINGS_KEY).map(String::as_str));
        assert_eq!((got.mode, got.level, got.action), (crate::explicit::Mode::Servers, crate::explicit::Level::Standard, crate::explicit::Action::Blur));
        let (out, _) = export(&f);
        let back: Value = serde_json::from_str(out[crate::explicit::SETTINGS_KEY].as_str().unwrap()).unwrap();
        assert_eq!(back, json!({"mode":"servers","blurProfileImages":true,"level":"standard","action":"blur"}));
        // The device-local notice flag never travels.
        let mut f = Fake::default();
        f.s.insert(crate::explicit::UNAVAILABLE_NOTICE_KEY.into(), "1".into());
        assert!(!export(&f).0.contains_key(crate::explicit::UNAVAILABLE_NOTICE_KEY));
    }

    #[test]
    fn round_trip_keeps_mapped_and_desktop_only_fields() {
        let desktop = json!({"desktop_notifications_enabled": false, "master_volume": 0.35, "show_preview": "hidden", "keywords": ["lunch", "deploy"],
            "dnd_schedule": {"enabled": true, "start_minute": 1260, "end_minute": 420, "days": [1,2,3]},
            "dnd_auto": {"when_in_call": true, "when_in_game": true}, "idle_timeout_minutes": 15,
            "sounds": {"message": {"file": "ding.wav"}}, "flash_taskbar": true});
        let mut kv = Map::new();
        kv.insert(NOTIF_KEY.into(), Value::String(desktop.to_string()));
        let mut f = Fake::default();
        apply(&mut f, import(&kv, Some(&json!({"noiseSuppression": false, "micVolume": 130, "micDeviceId": "dev-x"}))));
        assert_eq!(f.s["notif.master_volume"], "35");
        assert_eq!(f.s["notif.keywords"], "lunch\ndeploy");
        assert_eq!(f.s["notif.dnd_days"], "123");
        assert_eq!(f.s["voice.noise_suppression_mode"], "off");
        assert_eq!(f.s["voice.mic_volume"], "130");
        assert!(!f.s.contains_key("voice.mic_device"), "device ids never imported");
        let (out, voice) = export(&f);
        let p: Value = serde_json::from_str(out[NOTIF_KEY].as_str().unwrap()).unwrap();
        assert_eq!(p["desktop_notifications_enabled"], false);
        assert_eq!(p["master_volume"], 0.35);
        assert_eq!(p["show_preview"], "hidden");
        assert_eq!(p["keywords"], json!(["lunch", "deploy"]));
        assert_eq!(p["dnd_schedule"]["days"], json!([1, 2, 3]));
        assert_eq!(p["dnd_schedule"]["start_minute"], 1260);
        assert_eq!(p["dnd_auto"]["when_in_game"], true, "desktop-only field survives via passthrough");
        assert_eq!(p["sounds"]["message"]["file"], "ding.wav");
        assert_eq!(p["flash_taskbar"], true);
        assert_eq!(voice["noiseSuppression"], false);
        assert_eq!(voice["micVolume"], 130);
    }

    #[test]
    fn desktop_strong_survives_a_phone_round_trip_untouched() {
        // Phones offer Off / Light only and read a stored "strong" as Light (app side). The core must NOT rewrite it:
        // restore keeps the raw value and a backup exported from the phone still says Strong, so the desktop keeps its mode.
        let mut f = Fake::default();
        apply(&mut f, import(&Map::new(), Some(&json!({"noiseSuppression": true, "noiseSuppressionMode": "strong"}))));
        assert_eq!(f.s["voice.noise_suppression_mode"], "strong");
        let (_, voice) = export(&f);
        assert_eq!(voice["noiseSuppression"], true);
        assert_eq!(voice["noiseSuppressionMode"], "strong");
    }

    #[test]
    fn link_warning_settings_round_trip_in_desktops_exact_format() {
        // What desktop writes (setLinkWarningPrefs / write() in trustedDomains.ts).
        let d_trusted = r#"{"v":1,"domains":["example.com","foo.org"]}"#;
        let d_prefs = r#"{"v":1,"warn":false,"warnSuspicious":true}"#;
        let mut kv = Map::new();
        kv.insert(crate::leave_link::TRUSTED_KV_KEY.into(), json!(d_trusted));
        kv.insert(crate::leave_link::PREFS_KV_KEY.into(), json!(d_prefs));
        let mut f = Fake::default();
        apply(&mut f, import(&kv, None));
        assert_eq!(f.s["privacy.trusted_link_domains"], d_trusted);
        assert_eq!(f.s["privacy.link_warning"], d_prefs);
        assert_eq!(crate::leave_link::parse_trusted(f.s.get("privacy.trusted_link_domains").map(String::as_str)), ["example.com", "foo.org"]);
        let p = crate::leave_link::parse_prefs(f.s.get("privacy.link_warning").map(String::as_str));
        assert!(!p.warn && p.warn_suspicious);
        // phone -> desktop-format JSON, text-equal to what desktop would write.
        let (out, _) = export(&f);
        assert_eq!(out[crate::leave_link::TRUSTED_KV_KEY], json!(d_trusted));
        assert_eq!(out[crate::leave_link::PREFS_KV_KEY], json!(d_prefs));
        // phone -> vault -> phone
        let mut g = Fake::default();
        apply(&mut g, import(&out, None));
        assert_eq!(g.s["privacy.trusted_link_domains"], f.s["privacy.trusted_link_domains"]);
        assert_eq!(g.s["privacy.link_warning"], f.s["privacy.link_warning"]);
    }

    #[test]
    fn link_warning_import_cleans_bad_entries_and_never_wipes_on_garbage() {
        let mut kv = Map::new();
        kv.insert(crate::leave_link::TRUSTED_KV_KEY.into(), json!(r#"{"v":1,"domains":["B.com","ok.com","ok.com","-bad-",5,"a.io"]}"#));
        kv.insert(crate::leave_link::PREFS_KV_KEY.into(), json!(r#"{"warn":"no","warnSuspicious":false}"#));
        let mut f = Fake::default();
        apply(&mut f, import(&kv, None));
        assert_eq!(f.s["privacy.trusted_link_domains"], r#"{"v":1,"domains":["a.io","ok.com"]}"#);
        assert_eq!(f.s["privacy.link_warning"], r#"{"v":1,"warn":true,"warnSuspicious":false}"#, "only an explicit false turns a toggle off");
        let mut bad = Map::new();
        bad.insert(crate::leave_link::TRUSTED_KV_KEY.into(), json!("not json"));
        bad.insert(crate::leave_link::PREFS_KV_KEY.into(), json!("[1]"));
        assert!(import(&bad, None).is_empty());
        let mut empty = Map::new();
        empty.insert(crate::leave_link::TRUSTED_KV_KEY.into(), json!(r#"{"v":1,"domains":[]}"#));
        apply(&mut f, import(&empty, None));
        assert_eq!(f.s["privacy.trusted_link_domains"], r#"{"v":1,"domains":[]}"#);
        let (out, _) = export(&Fake::default());
        assert!(!out.contains_key(crate::leave_link::TRUSTED_KV_KEY) && !out.contains_key(crate::leave_link::PREFS_KV_KEY));
    }

    #[test]
    fn manual_noise_gate_round_trips_and_is_clamped() {
        let mut f = Fake::default();
        apply(&mut f, import(&Map::new(), Some(&json!({"voiceGateManual": true, "voiceGateManualDb": -62.4}))));
        assert_eq!(f.s["voice.voice_gate_manual"], "true");
        assert_eq!(f.s["voice.voice_gate_manual_db"], "-62");
        let (_, voice) = export(&f);
        assert_eq!(voice["voiceGateManual"], true);
        assert_eq!(voice["voiceGateManualDb"], -62);
        let mut g = Fake::default();
        apply(&mut g, import(&Map::new(), Some(&json!({"voiceGateManualDb": -500}))));
        assert_eq!(g.s["voice.voice_gate_manual_db"], "-80", "clamped to the desktop range -80..-20");
        let (_, voice) = export(&Fake::default());
        assert_eq!(voice["voiceGateManual"], false, "off by default");
        assert_eq!(voice["voiceGateManualDb"], -55);
    }

    #[test]
    fn partial_blobs_never_reset_other_settings_and_bad_values_are_ignored() {
        let mut kv = Map::new();
        kv.insert(NOTIF_KEY.into(), Value::String(json!({"show_preview": "bogus", "idle_timeout_minutes": 7, "master_volume": "loud"}).to_string()));
        let w = import(&kv, None);
        assert!(w.iter().all(|x| !matches!(x, Write::Setting(k, _) if k == "notif.show_preview" || k == "notif.idle_timeout_minutes" || k == "notif.master_volume")));
        assert!(import(&Map::new(), None).is_empty());
    }
}
