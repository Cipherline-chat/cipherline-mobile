//! App themes across the FFI (core `cl_sync::app_theme`, spec `docs/specs/app-themes.md`): resolved palettes the
//! UIs paint from (opaque 0xAARRGGBB, never CSS strings), validation, share codes / links / files, the custom theme
//! library and the device's choice. A custom theme's colours are used exactly as picked (no readability guard, desktop
//! 7a3af7486): `ThemeCheckFfi.adjustments`, `ThemeLinkFfi.adjusted` and `theme_audit` were removed with it.
use super::*;
use cl_sync::app_theme::{self as at, library as tl, link as tk, CustomThemeDef, Scheme, Theme};
use cl_sync::own_sync::themes::{LibraryRefusal, ResolvedChoice};

/// One custom theme definition (desktop `CustomThemeDef`). `colors` = the 9 knobs in `theme_knobs()` order,
/// `#rrggbb`. `base` = "dark" | "light".
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemeDefFfi {
    pub name: String,
    pub base: String,
    pub colors: Vec<String>,
    pub glow: bool,
}

/// A complete resolved theme: every colour the apps paint with, 0xAARRGGBB. Field names = desktop tokens.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemePaletteFfi {
    /// Built-in id, or the custom theme's BASE id ("dark" / "light").
    pub id: String,
    /// The library id of a custom theme (or "preview"); None for a built-in.
    pub custom_id: Option<String>,
    pub name: String,
    /// "dark" | "light".
    pub scheme: String,
    pub high_contrast: bool,
    pub name_min_contrast: f64,
    pub abyss: u32, pub deep: u32, pub surface: u32, pub raise: u32, pub border: u32, pub sink: u32,
    pub lume: u32, pub lume_hi: u32, pub lume_press: u32, pub lume_deep: u32, pub on_lume: u32,
    pub flash: u32, pub flash_press: u32, pub flash_deep: u32, pub on_flash: u32,
    pub glow: u32, pub on_glow: u32, pub ok: u32, pub danger: u32,
    pub text: u32, pub muted: u32, pub faint: u32,
    pub border_strong: u32, pub bright: u32, pub shade: u32, pub dot_hole: u32,
    pub lume_text: u32, pub flash_text: u32, pub glow_text: u32, pub ok_text: u32, pub danger_text: u32, pub info_text: u32,
    pub lume_ui: u32, pub ok_dot: u32, pub idle_dot: u32, pub dnd_dot: u32, pub offline_dot: u32,
    pub pure_white: u32, pub pure_black: u32,
    pub code_text: u32, pub code_kw: u32, pub code_str: u32, pub code_num: u32, pub code_lit: u32, pub code_type: u32, pub code_add: u32, pub code_del: u32,
    pub keys_alert: u32, pub keys_ink: u32,
    pub lume_tint: u32, pub flash_tint: u32, pub scrim_egg: u32, pub scrim_egg_core: u32, pub overlay_hover: u32, pub overlay_press: u32, pub scrim: u32,
    /// The accent glow (desktop `glow-lume`: its rgba, 0 = no glow) and the hot one (`glow-lume-hot`).
    pub glow_soft: u32,
    pub glow_hot: u32,
    /// Desktop's `elev-*` ladder is a real shadow (Light) rather than none.
    pub elevated: bool,
    /// The first-paint backdrop, top -> bottom.
    pub boot_gradient: Vec<u32>,
}

fn argb(css: &str) -> u32 {
    let parsed = cl_sync::card_style::parse_color(&serde_json::Value::String(css.trim().to_owned()));
    let Some(rgba) = parsed.as_deref().and_then(cl_sync::card_style::rgba_of) else { return 0 };
    let a = (rgba[3] * 255.0).round().clamp(0.0, 255.0) as u32;
    (a << 24) | ((rgba[0] as u32) << 16) | ((rgba[1] as u32) << 8) | rgba[2] as u32
}

/// The colour of the first `rgba(...)` in a CSS shadow, 0 for none / transparent.
fn shadow_colour(css: &str) -> u32 {
    match css.find("rgba(").and_then(|i| css[i..].find(')').map(|j| &css[i..=i + j])) { Some(c) => argb(c), None => 0 }
}

pub(crate) fn palette_ffi(t: &Theme) -> ThemePaletteFfi {
    let p = |k: &str| argb(t.p(k));
    let a = |k: &str| argb(t.a(k));
    ThemePaletteFfi {
        id: t.id.clone(), custom_id: t.custom_id.clone(), name: t.name.clone(), scheme: t.scheme.as_str().into(),
        high_contrast: t.high_contrast, name_min_contrast: t.name_min_contrast,
        abyss: p("abyss"), deep: p("deep"), surface: p("surface"), raise: p("raise"), border: p("border"), sink: p("sink"),
        lume: p("lume"), lume_hi: p("lume-hi"), lume_press: p("lume-press"), lume_deep: p("lume-deep"), on_lume: p("on-lume"),
        flash: p("flash"), flash_press: p("flash-press"), flash_deep: p("flash-deep"), on_flash: p("on-flash"),
        glow: p("glow"), on_glow: p("on-glow"), ok: p("ok"), danger: p("danger"),
        text: p("text"), muted: p("muted"), faint: p("faint"),
        border_strong: p("border-strong"), bright: p("bright"), shade: p("shade"), dot_hole: p("dot-hole"),
        lume_text: p("lume-text"), flash_text: p("flash-text"), glow_text: p("glow-text"), ok_text: p("ok-text"), danger_text: p("danger-text"), info_text: p("info-text"),
        lume_ui: p("lume-ui"), ok_dot: p("ok-dot"), idle_dot: p("idle-dot"), dnd_dot: p("dnd-dot"), offline_dot: p("offline-dot"),
        pure_white: p("pure-white"), pure_black: p("pure-black"),
        code_text: p("code-text"), code_kw: p("code-kw"), code_str: p("code-str"), code_num: p("code-num"), code_lit: p("code-lit"), code_type: p("code-type"), code_add: p("code-add"), code_del: p("code-del"),
        keys_alert: p("keys-alert"), keys_ink: p("keys-ink"),
        lume_tint: a("lume-tint"), flash_tint: a("flash-tint"), scrim_egg: a("scrim-egg"), scrim_egg_core: a("scrim-egg-core"),
        overlay_hover: a("overlay-hover"), overlay_press: a("overlay-press"), scrim: a("scrim"),
        glow_soft: shadow_colour(t.e("glow-lume")), glow_hot: shadow_colour(t.e("glow-lume-hot")),
        elevated: t.e("elev-1") != "0 0 0 0 transparent",
        boot_gradient: t.boot_gradient.iter().map(|c| argb(c)).collect(),
    }
}

fn scheme_of(s: &str) -> Option<Scheme> { match s { "dark" => Some(Scheme::Dark), "light" => Some(Scheme::Light), _ => None } }

/// FFI def -> the raw JSON object desktop would see (validated later by normalize).
fn def_value(d: &ThemeDefFfi) -> serde_json::Value {
    let mut colors = serde_json::Map::new();
    for (k, c) in at::KNOBS.iter().zip(&d.colors) { colors.insert((*k).into(), serde_json::Value::String(c.clone())); }
    serde_json::json!({ "v": 1, "name": d.name, "base": d.base, "colors": colors, "glow": d.glow })
}

pub(crate) fn def_ffi(d: &CustomThemeDef) -> ThemeDefFfi {
    ThemeDefFfi { name: d.name.clone(), base: d.base.as_str().into(), colors: d.colors.to_vec(), glow: d.glow }
}

/// A def the UI built (always from validated colours): normalised, or the base seed when it is junk.
fn def_core(d: &ThemeDefFfi) -> Option<CustomThemeDef> { at::normalize(&def_value(d)).ok().map(|n| n.def) }

/// The validator's verdict on a def / an import / a code.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemeCheckFfi {
    pub ok: bool,
    /// Desktop error code (`bad-colour`, …) and its text; empty when ok.
    pub error: String,
    pub error_text: String,
    /// The def to USE / store: the colours exactly as given. None when refused.
    pub def: Option<ThemeDefFfi>,
    /// The derived theme (id "preview").
    pub theme: Option<ThemePaletteFfi>,
}

fn check_ffi(r: Result<at::Normalized, at::ThemeError>) -> ThemeCheckFfi {
    match r {
        Ok(n) => {
            let theme = palette_ffi(&at::derive(&n.def, at::PREVIEW_ID));
            ThemeCheckFfi { ok: true, error: String::new(), error_text: String::new(), def: Some(def_ffi(&n.def)), theme: Some(theme) }
        }
        Err(e) => ThemeCheckFfi { ok: false, error: e.code().into(), error_text: e.text().into(), def: None, theme: None },
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemePreferenceFfi { pub id: String, pub label: String, pub description: String }

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemeKnobFfi { pub key: String, pub label: String, pub hint: String }

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemePresetFfi { pub key: String, pub label: String, pub blurb: String, pub def: ThemeDefFfi }

/// A theme link in a message, for the chat card. `kind` = "none" | "invalid" | "ok".
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemeLinkFfi {
    pub kind: String,
    pub code: Option<String>,
    pub def: Option<ThemeDefFfi>,
    pub theme: Option<ThemePaletteFfi>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct StoredThemeFfi { pub id: String, pub def: ThemeDefFfi, pub theme: ThemePaletteFfi }

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemeWriteFfi { pub ok: bool, pub theme: Option<StoredThemeFfi>, pub error_text: String }

/// The device's choice. `kind` = "builtin" (`pref` = a preference id incl. "system") | "custom" (`custom_id`, `def`).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ThemeChoiceFfi { pub kind: String, pub pref: String, pub custom_id: Option<String>, pub def: Option<ThemeDefFfi> }

fn stored_ffi(t: &tl::StoredTheme) -> StoredThemeFfi {
    StoredThemeFfi { id: t.id.clone(), def: def_ffi(&t.def), theme: palette_ffi(&at::derive(&t.def, &t.id)) }
}

fn write_ffi(r: Result<tl::StoredTheme, LibraryRefusal>) -> ThemeWriteFfi {
    match r {
        Ok(t) => ThemeWriteFfi { ok: true, theme: Some(stored_ffi(&t)), error_text: String::new() },
        Err(e) => ThemeWriteFfi { ok: false, theme: None, error_text: e.text().into() },
    }
}

/// A built-in theme by id (unknown = Dark).
#[uniffi::export]
pub fn theme_builtin(id: String) -> ThemePaletteFfi { palette_ffi(&Theme::from_builtin(at::builtin(&id))) }

/// A preference (incl. "system") -> the built-in it shows now, given the OS state.
#[uniffi::export]
pub fn theme_for_preference(pref: String, system_dark: bool, system_more_contrast: bool) -> ThemePaletteFfi {
    theme_builtin(at::theme_id_for_preference(&pref, system_dark, system_more_contrast).into())
}

/// The picker's six choices, in order.
#[uniffi::export]
pub fn theme_preferences() -> Vec<ThemePreferenceFfi> {
    at::THEME_PREFERENCES.iter().map(|p| ThemePreferenceFfi { id: (*p).into(), label: at::preference_label(p).unwrap_or_default().into(), description: at::preference_description(p).unwrap_or_default().into() }).collect()
}

#[uniffi::export]
pub fn theme_knobs() -> Vec<ThemeKnobFfi> {
    at::KNOBS.iter().map(|k| { let (l, h) = at::knob_label(k); ThemeKnobFfi { key: (*k).into(), label: l.into(), hint: h.into() } }).collect()
}

#[uniffi::export]
pub fn theme_presets() -> Vec<ThemePresetFfi> {
    at::presets().into_iter().map(|p| ThemePresetFfi {
        key: p.key.into(),
        label: match p.key { "dark" => "Dark".into(), "light" => "Light".into(), _ => p.def.name.clone() },
        blurb: p.blurb.into(), def: def_ffi(&p.def),
    }).collect()
}

/// "Create theme": seeded from the built-in on screen (its colours; base = its scheme), or from a base.
#[uniffi::export]
pub fn theme_seed(builtin_id: Option<String>, base: Option<String>) -> ThemeDefFfi {
    match (builtin_id, base.as_deref().and_then(scheme_of)) {
        (Some(id), _) => def_ffi(&at::from_theme_id(&id, at::DEFAULT_NAME)),
        (None, Some(b)) => def_ffi(&at::from_base(b, at::DEFAULT_NAME)),
        (None, None) => def_ffi(&at::from_base(Scheme::Dark, at::DEFAULT_NAME)),
    }
}

/// The editor's Base switch: a new ground for `base`, the accent and danger picks carried over (desktop setBase).
#[uniffi::export]
pub fn theme_switch_base(def: ThemeDefFfi, base: String) -> ThemeDefFfi {
    let Some(b) = scheme_of(&base) else { return def };
    if def.base == base { return def; }
    let mut seed = at::from_base(b, &def.name);
    if let (Some(acc), Some(dan)) = (def.colors.get(5), def.colors.get(7)) { seed.colors[5] = acc.clone(); seed.colors[7] = dan.clone(); }
    seed.glow = if b == Scheme::Dark { def.glow } else { false };
    def_ffi(&seed)
}

/// Run the validator on a def the editor holds (colours as picked; they come back unchanged).
#[uniffi::export]
pub fn theme_check(def: ThemeDefFfi) -> ThemeCheckFfi { check_ffi(at::normalize(&def_value(&def))) }

/// Pasted text or a file's contents: a code, a theme link or the JSON. Files above 16 KiB are refused by the caller
/// with `theme_file_too_large_text()`.
#[uniffi::export]
pub fn theme_parse_import(text: String) -> ThemeCheckFfi { check_ffi(at::parse_import(&text)) }

#[uniffi::export]
pub fn theme_file_max_bytes() -> u32 { at::FILE_MAX_BYTES as u32 }

#[uniffi::export]
pub fn theme_encode_code(def: ThemeDefFfi) -> String { def_core(&def).map(|d| at::encode_share_code(&d)).unwrap_or_default() }

#[uniffi::export]
pub fn theme_link(def: ThemeDefFfi) -> String { def_core(&def).map(|d| tk::build_link(&d)).unwrap_or_default() }

#[uniffi::export]
pub fn theme_file_json(def: ThemeDefFfi) -> String { def_core(&def).map(|d| at::theme_file_json(&d)).unwrap_or_default() }

#[uniffi::export]
pub fn theme_file_name(name: String) -> String { at::safe_file_name(&name) }

/// "Send to a friend": the note (≤ 300) then the link on its own line.
#[uniffi::export]
pub fn theme_share_message(def: ThemeDefFfi, note: String) -> String { def_core(&def).map(|d| tk::share_message(&d, &note)).unwrap_or_default() }

/// A URL from a message: none / invalid / a validated theme (never fetched).
#[uniffi::export]
pub fn theme_parse_link(url: String) -> ThemeLinkFfi {
    match tk::parse_link(&url) {
        tk::LinkParse::None => ThemeLinkFfi { kind: "none".into(), code: None, def: None, theme: None },
        tk::LinkParse::Invalid => ThemeLinkFfi { kind: "invalid".into(), code: None, def: None, theme: None },
        tk::LinkParse::Ok { code, theme } => ThemeLinkFfi {
            kind: "ok".into(), code: Some(code),
            theme: Some(palette_ffi(&at::derive(&theme.def, at::PREVIEW_ID))), def: Some(def_ffi(&theme.def)),
        },
    }
}

#[uniffi::export]
pub fn theme_is_link(url: String) -> bool { tk::is_theme_link_url(&url) }

/// An opened URL (App Link `https://cipherline.chat/theme#…` or `cipherline://theme#…`) -> its share code (shape only).
#[uniffi::export]
pub fn theme_code_from_opened_url(url: String) -> Option<String> {
    tk::code_from_deep_link(&url).or_else(|| tk::code_from_link(&url))
}

/// Recognises an opened URL as a theme link at all (so a malformed one still opens the import page with its error).
#[uniffi::export]
pub fn theme_is_opened_url(url: String) -> bool {
    tk::is_theme_link_url(&url) || url.get(..18).is_some_and(|p| p.eq_ignore_ascii_case("cipherline://theme"))
}

/// Plain-text previews: theme links read "Theme: <name>" / "Theme link".
#[uniffi::export]
pub fn theme_label_links(text: String) -> String { tk::label_links(&text) }

#[uniffi::export]
pub fn theme_same_look(a: ThemeDefFfi, b: ThemeDefFfi) -> bool {
    match (scheme_of(&a.base), scheme_of(&b.base)) {
        (Some(x), Some(y)) if a.colors.len() == 9 && b.colors.len() == 9 => {
            let mk = |d: &ThemeDefFfi, s: Scheme| CustomThemeDef { name: d.name.clone(), base: s, colors: std::array::from_fn(|i| d.colors[i].clone()), glow: d.glow };
            at::same_look(&mk(&a, x), &mk(&b, y))
        }
        _ => false,
    }
}

/// The editor's contrast readout: INFORMATION only (desktop keeps it); nothing is ever blocked or adjusted on it.
#[uniffi::export]
pub fn theme_contrast(a: String, b: String) -> f64 { at::contrast_ratio(&a, &b) }

#[uniffi::export]
pub fn theme_format_ratio(r: f64) -> String { at::format_ratio(r) }

#[uniffi::export]
impl ClEngine {
    /// "Your themes", display order.
    pub fn theme_library(&self) -> Vec<StoredThemeFfi> { self.engine.theme_library().iter().map(stored_ffi).collect() }

    pub fn theme_create(&self, def: ThemeDefFfi) -> ThemeWriteFfi {
        match def_core(&def) { Some(d) => write_ffi(self.engine.theme_create(&d)), None => write_ffi(Err(LibraryRefusal::Invalid)) }
    }

    pub fn theme_update(&self, id: String, def: ThemeDefFfi) -> ThemeWriteFfi {
        match def_core(&def) { Some(d) => write_ffi(self.engine.theme_update(&id, &d)), None => write_ffi(Err(LibraryRefusal::Invalid)) }
    }

    pub fn theme_duplicate(&self, id: String) -> ThemeWriteFfi { write_ffi(self.engine.theme_duplicate(&id)) }

    pub fn theme_remove(&self, id: String) -> bool { self.engine.theme_remove(&id).is_ok() }

    /// USER action: a built-in preference (incl. "system").
    pub fn theme_choose_builtin(&self, pref: String) -> bool { self.engine.theme_choose_builtin(&pref) }

    /// USER action: a library theme.
    pub fn theme_choose_custom(&self, id: String) -> bool { self.engine.theme_choose_custom(&id) }

    /// What this device shows (system not resolved: the app resolves it with the OS state).
    pub fn theme_choice(&self) -> ThemeChoiceFfi {
        match self.engine.active_theme_resolved() {
            ResolvedChoice::Builtin(p) => ThemeChoiceFfi { kind: "builtin".into(), pref: p, custom_id: None, def: None },
            ResolvedChoice::Custom { id, def } => ThemeChoiceFfi { kind: "custom".into(), pref: "custom".into(), custom_id: Some(id), def: Some(def_ffi(&def)) },
        }
    }

    /// The palette this device shows now.
    pub fn theme_active_palette(&self, system_dark: bool, system_more_contrast: bool) -> ThemePaletteFfi {
        match self.engine.active_theme_resolved() {
            ResolvedChoice::Builtin(p) => theme_for_preference(p, system_dark, system_more_contrast),
            ResolvedChoice::Custom { id, def } => palette_ffi(&at::derive(&def, &id)),
        }
    }
}
