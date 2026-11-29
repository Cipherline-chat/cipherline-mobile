//! How a profile theme (primary + accent, `#rrggbb`) LOOKS on a profile — desktop
//! `utils/profileTheme.ts` (`themeSurface` / `safeTint` / `matchTint`), ported once here so Android
//! and iOS paint the same colours.
//!
//! The rule (desktop's): the profile keeps its light text, and each theme colour is mixed into the
//! card's dark navy only as far as the dimmest text on it still reads at WCAG 4.5:1 or better. A
//! near-white or neon theme therefore becomes a dimmer wash instead of washing the text out (text
//! never has to flip), while the pair's true colours still show undimmed on the frame / accents.
//!
//! The phone draws one more, dimmer text colour than the desktop card (`faint`, #919bb7, used for
//! section labels and tags), so the check runs against that one: every text tone on a themed
//! profile is guaranteed ≥ 4.5:1 against both gradient stops.

/// The card's own navy (`cl-deep`).
pub const CARD_BASE: &str = "#131a30";
/// Desktop's muted text (`cl-muted`).
pub const CARD_TEXT_MUTED: &str = "#a7b3d4";
/// The phone's dimmest text tone (`ClTone.Tertiary` / `faint`).
pub const CARD_TEXT_FAINT: &str = "#919bb7";
pub const MIN_TEXT_CONTRAST: f64 = 4.5;
/// The strongest wash allowed (before the contrast cap) — desktop `MAX_TINT`.
pub const MAX_TINT: f64 = 0.42;

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeSurface {
    /// Tinted gradient stops behind the text (top, bottom).
    pub from: String,
    pub to: String,
    /// The pair's true colours (frame, swatches).
    pub primary: String,
    pub accent: String,
    /// Background next to the avatar (avatar / status-dot ring).
    pub ring: String,
    /// The colour decorations / effects take by default ("Match theme").
    pub tint: String,
    /// Worst text contrast across both stops for the dimmest text tone (always ≥ 4.5).
    pub min_contrast: f64,
}

/// `#rrggbb` (either case) → rgb; anything else → None.
pub fn parse_hex(hex: &str) -> Option<[f64; 3]> {
    let h = hex.trim();
    let d = h.strip_prefix('#')?;
    if d.len() != 6 || !d.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(d, 16).ok()?;
    Some([((n >> 16) & 255) as f64, ((n >> 8) & 255) as f64, (n & 255) as f64])
}

fn to_hex(rgb: [f64; 3]) -> String {
    let c = |v: f64| v.round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", c(rgb[0]), c(rgb[1]), c(rgb[2]))
}

fn lum_rgb(rgb: [f64; 3]) -> f64 {
    let ch = |c: f64| {
        let s = c / 255.0;
        if s <= 0.03928 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(rgb[0]) + 0.7152 * ch(rgb[1]) + 0.0722 * ch(rgb[2])
}

/// WCAG relative luminance of `#rrggbb` (0 for garbage).
pub fn luminance(hex: &str) -> f64 {
    parse_hex(hex).map(lum_rgb).unwrap_or(0.0)
}

/// WCAG contrast ratio of two colours.
pub fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `t` of the way from `base` to `color` (0 = base), as `#rrggbb`.
pub fn mix(base: &str, color: &str, t: f64) -> String {
    let (a, b) = (parse_hex(base).unwrap_or([0.0; 3]), parse_hex(color).unwrap_or([0.0; 3]));
    let k = t.clamp(0.0, 1.0);
    to_hex([a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k, a[2] + (b[2] - a[2]) * k])
}

fn reads(color: &str, t: f64) -> bool {
    let bg = mix(CARD_BASE, color, t);
    contrast(CARD_TEXT_MUTED, &bg) >= MIN_TEXT_CONTRAST && contrast(CARD_TEXT_FAINT, &bg) >= MIN_TEXT_CONTRAST
}

/// The strongest tint (0..=MAX_TINT) of `color` over the card base that keeps every text tone ≥ 4.5:1.
pub fn safe_tint(color: &str) -> f64 {
    if reads(color, MAX_TINT) {
        return MAX_TINT;
    }
    let (mut lo, mut hi) = (0.0, MAX_TINT);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if reads(color, mid) { lo = mid } else { hi = mid }
    }
    lo
}

/// Desktop `matchTint`: the lighter of the pair, lifted until it reads on the dark card (luminance ≥ 0.2).
pub fn match_tint(primary: &str, accent: &str) -> String {
    let mut c = if luminance(accent) >= luminance(primary) { accent.to_ascii_lowercase() } else { primary.to_ascii_lowercase() };
    let mut t = 0.1;
    while luminance(&c) < 0.2 && t <= 1.0 + 1e-9 {
        c = mix(&c, "#ffffff", t);
        t += 0.1;
    }
    c
}

/// The surface a theme paints, or None when either colour is not `#rrggbb` (garbage = the default look).
pub fn theme_surface(primary: &str, accent: &str) -> Option<ThemeSurface> {
    parse_hex(primary)?;
    parse_hex(accent)?;
    let (primary, accent) = (primary.trim().to_ascii_lowercase(), accent.trim().to_ascii_lowercase());
    let from = mix(CARD_BASE, &primary, safe_tint(&primary));
    let to = mix(CARD_BASE, &accent, safe_tint(&accent));
    let worst = |bg: &str| contrast(CARD_TEXT_MUTED, bg).min(contrast(CARD_TEXT_FAINT, bg));
    let min_contrast = worst(&from).min(worst(&to));
    Some(ThemeSurface {
        ring: mix(&from, &to, 0.3),
        tint: match_tint(&primary, &accent),
        from, to, primary, accent, min_contrast,
    })
}


/// THE direction every themed profile surface is painted in — desktop `themeCardStyle`'s CSS
/// `linear-gradient(165deg, from, to)`: the first colour at the top, the second at the bottom, tilted
/// 15° (profile-preview lane: the Style preview, swatches, DM card and member card drifted to
/// left→right / diagonal defaults). One definition, used by Android and iOS through the FFI.
pub const GRADIENT_ANGLE_DEG: f64 = 165.0;

/// The gradient line for a `w` x `h` box (CSS rules: through the centre, long enough that the corners
/// get the end colours): `(x0, y0, x1, y1)` in the box's coordinates, y down. `offset_y` shifts the box
/// down the line (a slice of a taller gradient — the page backdrop drawn behind pinned bars).
pub fn gradient_line(w: f64, h: f64, offset_y: f64) -> (f64, f64, f64, f64) {
    let a = GRADIENT_ANGLE_DEG.to_radians();
    let (dx, dy) = (a.sin(), -a.cos());
    let len = (w * a.sin()).abs() + (h * a.cos()).abs();
    let (cx, cy) = (w / 2.0, h / 2.0 - offset_y);
    (cx - dx * len / 2.0, cy - dy * len / 2.0, cx + dx * len / 2.0, cy + dy * len / 2.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Desktop THEME_PRESETS.
    const PRESETS: &[(&str, &str)] = &[
        ("#25e0c8", "#0e8f7c"), ("#ffc94d", "#ff6b5e"), ("#ff6b5e", "#b23a30"), ("#5e8ee0", "#25e0c8"),
        ("#4ade80", "#25e0c8"), ("#243056", "#0b0f1e"), ("#ff8fb1", "#ff6b5e"), ("#ffc94d", "#0e8f7c"),
    ];

    #[test]
    fn every_preset_keeps_text_readable() {
        for (p, a) in PRESETS {
            let s = theme_surface(p, a).unwrap();
            assert!(s.min_contrast >= MIN_TEXT_CONTRAST, "{p}/{a}: {}", s.min_contrast);
            assert!(contrast("#f4f7ff", &s.from) >= 7.0 && contrast("#f4f7ff", &s.to) >= 7.0);
        }
    }

    #[test]
    fn worst_case_colours_dim_instead_of_washing_out() {
        for (p, a) in [("#ffffff", "#ffffff"), ("#00ff00", "#ffff00"), ("#ff00ff", "#00ffff"), ("#ffffff", "#000000")] {
            let s = theme_surface(p, a).unwrap();
            assert!(s.min_contrast >= MIN_TEXT_CONTRAST, "{p}/{a}: {}", s.min_contrast);
        }
        // White can only be mixed in a little.
        assert!(safe_tint("#ffffff") < 0.2);
    }

    #[test]
    fn dark_theme_gets_the_full_wash() {
        assert_eq!(safe_tint("#243056"), MAX_TINT);
        assert_eq!(safe_tint("#0b0f1e"), MAX_TINT);
    }

    #[test]
    fn garbage_is_no_theme() {
        assert!(theme_surface("javascript:", "#112233").is_none());
        assert!(theme_surface("#12345", "#112233").is_none());
        assert!(theme_surface("#112233", "").is_none());
        assert!(theme_surface("#11223g", "#112233").is_none());
    }

    #[test]
    fn uppercase_is_normalised() {
        let s = theme_surface("#25E0C8", "#0E8F7C").unwrap();
        assert_eq!(s.primary, "#25e0c8");
        assert_eq!(s.accent, "#0e8f7c");
    }

    #[test]
    fn gradient_runs_top_to_bottom_at_165() {
        let (x0, y0, x1, y1) = gradient_line(100.0, 200.0, 0.0);
        // Starts above the top, ends below the bottom; mostly vertical, drifting right like CSS 165deg.
        assert!(y0 < 0.0 && y1 > 200.0);
        assert!(x1 > x0 && (x1 - x0) < (y1 - y0) / 3.0);
        // Symmetric about the centre.
        assert!(((x0 + x1) / 2.0 - 50.0).abs() < 1e-9 && ((y0 + y1) / 2.0 - 100.0).abs() < 1e-9);
        // CSS length rule: |w sin a| + |h cos a|.
        let a = GRADIENT_ANGLE_DEG.to_radians();
        let len = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
        assert!((len - (100.0 * a.sin().abs() + 200.0 * a.cos().abs())).abs() < 1e-9);
        // A slice further down the page shifts the line up by the offset.
        let (_, s0, _, s1) = gradient_line(100.0, 200.0, 50.0);
        assert!((s0 - (y0 - 50.0)).abs() < 1e-9 && (s1 - (y1 - 50.0)).abs() < 1e-9);
    }

    #[test]
    fn maths_matches_desktop() {
        assert_eq!(mix("#000000", "#ffffff", 0.5), "#808080");
        assert!((contrast("#000000", "#ffffff") - 21.0).abs() < 1e-9);
        assert!((luminance("#ffffff") - 1.0).abs() < 1e-9);
        // Desktop matchTint: Lume's lighter colour is already bright enough.
        assert_eq!(match_tint("#25e0c8", "#0e8f7c"), "#25e0c8");
        // A dark pair is lifted toward white until it reads.
        assert!(luminance(&match_tint("#243056", "#0b0f1e")) >= 0.2);
        let s = theme_surface("#25e0c8", "#0e8f7c").unwrap();
        assert_eq!(s.ring, mix(&s.from, &s.to, 0.3));
    }
}
