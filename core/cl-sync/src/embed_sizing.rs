//! Link-embed media sizing and the designed picture's colours — desktop 2026-11-24 (`embeds-media-sizing` @
//! c191ed5d0): `components/embeds/mediaSize.ts` (size follows the media, docs/plans/embeds.md §11) and the pure half of
//! `utils/linkEmbeds/designedThumb.ts` ("always a thumbnail": the designed card picture's letter / hue / accent). Ported
//! verbatim; vectors produced by running the desktop TypeScript (test-vectors/link-embeds.json). Pure; the drawing is done by
//! each phone with the same geometry.

/// The box caps (CSS px on desktop = dp / pt on the phones): widest landscape, tallest portrait, and an area ceiling so sizes
/// change smoothly through square (∞ = plain fit-in-box).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MediaCaps { pub max_w: f64, pub max_h: f64, pub area: f64 }

/// expanded 400 × 448 (area 252 × 448): 16:9 = 400 × 225, 9:16 = 252 × 448, 1:1 = 336 × 336 — the player when playing too.
pub const EXPANDED: MediaCaps = MediaCaps { max_w: 400.0, max_h: 448.0, area: 252.0 * 448.0 };
/// The compact clip-card row's thumbnail: 16:9 = 184 × 103.5, 9:16 ≈ 84 × 150, 1:1 = 138.
pub const COMPACT_THUMB: MediaCaps = MediaCaps { max_w: 184.0, max_h: 150.0, area: 184.0 * 184.0 * 9.0 / 16.0 };
/// A picture in Compact (an image link, a compact post picture): plain fit in 320 × 240.
pub const COMPACT_PICTURE: MediaCaps = MediaCaps { max_w: 320.0, max_h: 240.0, area: f64::INFINITY };

pub fn caps(name: &str) -> MediaCaps {
    match name { "compactThumb" | "compact_thumb" => COMPACT_THUMB, "compactPicture" | "compact_picture" => COMPACT_PICTURE, _ => EXPANDED }
}

/// TikTok player/v1's narrowest usable width (measured on desktop 2026-11-24).
pub const TIKTOK_MIN_WIDTH: f64 = 252.0;
pub const ASPECT_MIN: f64 = 0.45;
pub const ASPECT_MAX: f64 = 2.4;

pub fn clamp_aspect(a: f64) -> f64 { a.max(ASPECT_MIN).min(ASPECT_MAX) }

/// w / h when both are real positive numbers.
pub fn aspect_of(w: Option<f64>, h: Option<f64>) -> Option<f64> {
    let (w, h) = (w?, h?);
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then(|| w / h)
}

/// Desktop `mediaBox`: the box for media of `aspect` under `caps`; `min_w` raises a narrower box (TikTok) keeping the aspect.
pub fn media_box(aspect: f64, caps: MediaCaps, min_w: f64) -> (f64, f64) {
    let a = clamp_aspect(if aspect.is_finite() && aspect > 0.0 { aspect } else { 16.0 / 9.0 });
    let mut w = caps.max_w.min(caps.max_h * a).min((caps.area * a).sqrt());
    if w < min_w { w = min_w; }
    let r = |n: f64| (n * 100.0).round_ties_even_js() / 100.0;
    (r(w), r(w / a))
}

/// JS `Math.round` (ties toward +∞).
trait JsRound { fn round_ties_even_js(self) -> f64; }
impl JsRound for f64 { fn round_ties_even_js(self) -> f64 { (self + 0.5).floor() } }

/// Where an embed's shape came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AspectSource { Media, Thumb, Provider, Default }

impl AspectSource { pub fn as_str(self) -> &'static str { match self { Self::Media => "media", Self::Thumb => "thumb", Self::Provider => "provider", Self::Default => "default" } } }

#[derive(Clone, Copy, Debug, Default)]
pub struct AspectInputs {
    pub media: Option<(Option<f64>, Option<f64>)>,
    /// (width, height, designed): a DESIGNED thumbnail says nothing about the media and is ignored.
    pub thumb: Option<(Option<f64>, Option<f64>, bool)>,
    pub provider: Option<f64>,
    pub provider_default: Option<f64>,
}

/// Desktop `pickAspect`: the provider's fixed shape, the media's size, the thumbnail's, the provider's usual shape, else 16:9
/// (`known` false only for the last).
pub fn pick_aspect(i: &AspectInputs) -> (f64, AspectSource, bool) {
    if let Some(p) = i.provider.filter(|p| *p > 0.0) { return (clamp_aspect(p), AspectSource::Provider, true); }
    if let Some(m) = i.media.and_then(|(w, h)| aspect_of(w, h)) { return (clamp_aspect(m), AspectSource::Media, true); }
    if let Some(t) = i.thumb.filter(|t| !t.2).and_then(|(w, h, _)| aspect_of(w, h)) { return (clamp_aspect(t), AspectSource::Thumb, true); }
    if let Some(p) = i.provider_default.filter(|p| *p > 0.0) { return (clamp_aspect(p), AspectSource::Provider, true); }
    (16.0 / 9.0, AspectSource::Default, false)
}

// ── the designed picture (colours / letter) ───────────────────────────────────────────────────────────────────────────

/// Desktop `designLetter` (= `siteLetter`).
pub fn design_letter(label: &str) -> String { crate::link_embeds::site_letter(label) }

/// Desktop `labelHue`: FNV-1a over the label's code points (lower-cased, `www.` dropped), 32-bit like `Math.imul`, 0-359.
pub fn label_hue(label: &str) -> u32 {
    let l = label.to_lowercase();
    let l = l.strip_prefix("www.").unwrap_or(&l);
    // JS starts from the Number 2166136261 (not yet an int32: an empty label keeps it, = 61); `^=` makes it an int32.
    let mut h: i64 = 2_166_136_261;
    for ch in l.chars() {
        let x = (h as u32 as i32) ^ (ch as i32);
        h = x.wrapping_mul(16_777_619) as i64;
    }
    (h.abs() % 360) as u32
}

fn hsl_to_hex(h: f64, s: f64, l: f64) -> String {
    let a = s * l.min(1.0 - l);
    let f = |n: f64| {
        let k = (n + h / 30.0) % 12.0;
        let c = l - a * (-1f64).max((k - 3.0).min(9.0 - k).min(1.0));
        format!("{:02x}", ((c * 255.0) + 0.5).floor() as i64)
    };
    format!("#{}{}{}", f(0.0), f(8.0), f(4.0))
}

fn rgb(hex: &str) -> [f64; 3] {
    let p = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0) as f64;
    [p(1), p(3), p(5)]
}

pub fn luminance(hex: &str) -> f64 {
    let c = rgb(hex).map(|v| v / 255.0).map(|v| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// Desktop `designAccent`: the page's colour when it is a real one (not near-white / near-black), else one from the label.
pub fn design_accent(label: &str, color: Option<&str>) -> String {
    if let Some(c) = color.filter(|c| c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())) {
        let c = c.to_ascii_lowercase();
        let l = luminance(&c);
        if l > 0.04 && l < 0.85 { return c; }
    }
    hsl_to_hex(label_hue(label) as f64, 0.55, 0.56)
}

/// `mix(a, b, t)` of the designed picture: a channel-wise blend, returned as `#rrggbb`.
pub fn mix(a: &str, b: &str, t: f64) -> String {
    let (x, y) = (rgb(a), rgb(b));
    let ch = |i: usize| ((x[i] * (1.0 - t) + y[i] * t) + 0.5).floor() as i64;
    format!("#{:02x}{:02x}{:02x}", ch(0), ch(1), ch(2))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn vectors() -> Value { serde_json::from_str(include_str!("../../../test-vectors/link-embeds.json")).unwrap() }
    fn num(v: &Value) -> Option<f64> { v.as_f64() }

    #[test]
    fn media_boxes_match_desktop() {
        let v = vectors();
        let rows = v["media_boxes"].as_array().unwrap();
        assert!(rows.len() > 100);
        for r in rows {
            let a = r["aspect"].as_f64().unwrap_or(f64::NAN);
            let (w, h) = media_box(a, caps(r["caps"].as_str().unwrap()), r["minW"].as_f64().unwrap());
            assert_eq!((w, h), (r["output"]["width"].as_f64().unwrap(), r["output"]["height"].as_f64().unwrap()), "{r}");
        }
    }

    /// Desktop mediaSize.test.ts, ported.
    #[test]
    fn round_four_sizes_and_invariants() {
        assert_eq!(media_box(9.0 / 16.0, EXPANDED, 0.0), (252.0, 448.0));
        assert_eq!(media_box(16.0 / 9.0, EXPANDED, 0.0), (400.0, 225.0));
        assert_eq!(media_box(1.0, EXPANDED, 0.0), (336.0, 336.0));
        assert_eq!(media_box(9.0 / 16.0, COMPACT_THUMB, 0.0), (84.38, 150.0));
        assert_eq!(media_box(16.0 / 9.0, COMPACT_THUMB, 0.0), (184.0, 103.5));
        assert_eq!(media_box(1.0, COMPACT_THUMB, 0.0), (138.0, 138.0));
        assert_eq!(media_box(16.0 / 9.0, COMPACT_PICTURE, 0.0), (320.0, 180.0));
        assert_eq!(media_box(9.0 / 16.0, COMPACT_PICTURE, 0.0), (135.0, 240.0));
        assert_eq!(media_box(1.0, COMPACT_PICTURE, 0.0), (240.0, 240.0));
        for c in [EXPANDED, COMPACT_THUMB, COMPACT_PICTURE] {
            let mut prev: Option<(f64, f64)> = None;
            let mut a = 0.3;
            while a <= 3.0 {
                let (w, h) = media_box(a, c, 0.0);
                assert!((w / h - clamp_aspect(a)).abs() < 0.01);
                assert!(w <= c.max_w + 0.01 && h <= c.max_h + 0.01);
                if c.area.is_finite() { assert!(w * h <= c.area * 1.001); }
                if let Some((pw, ph)) = prev { assert!((pw - w).abs() < c.max_w * 0.04 && (ph - h).abs() < c.max_h * 0.04, "smooth at {a}"); }
                prev = Some((w, h));
                a += 0.01;
            }
        }
        // POSITIVE CONTROL: the round-4 step rule jumps at square and the smoothness check would catch it.
        let step = |a: f64| if a < 0.98 { 448.0 * a } else if a <= 1.02 { 320.0 } else { 400.0 };
        assert!((step(0.97) - step(1.0)).abs() > 400.0 * 0.04);
        assert_eq!(media_box(f64::NAN, EXPANDED, 0.0), (400.0, 225.0));
        assert_eq!(media_box(0.0, EXPANDED, 0.0), (400.0, 225.0));
        // TikTok: the minimum width, keeping the aspect.
        assert_eq!(media_box(9.0 / 16.0, EXPANDED, TIKTOK_MIN_WIDTH).0, 252.0);
        assert_eq!(media_box(0.5, EXPANDED, TIKTOK_MIN_WIDTH), (252.0, 504.0));
        assert!(media_box(0.5, EXPANDED, 0.0).0 < TIKTOK_MIN_WIDTH);
    }

    #[test]
    fn pick_aspect_and_design_colours_match_desktop() {
        let v = vectors();
        for r in v["pick_aspect"].as_array().unwrap() {
            let i = &r["input"];
            let wh = |o: &Value| (num(&o["width"]), num(&o["height"]));
            let inp = AspectInputs {
                media: i.get("media").map(wh),
                thumb: i.get("thumb").map(|t| (num(&t["width"]), num(&t["height"]), t["designed"] == true)),
                provider: i.get("provider").and_then(Value::as_f64),
                provider_default: i.get("providerDefault").and_then(Value::as_f64),
            };
            let (a, src, known) = pick_aspect(&inp);
            assert!((a - r["output"]["aspect"].as_f64().unwrap()).abs() < 1e-12, "{r}");
            assert_eq!(src.as_str(), r["output"]["source"].as_str().unwrap(), "{r}");
            assert_eq!(known, r["output"]["known"].as_bool().unwrap(), "{r}");
        }
        for r in v["design"].as_array().unwrap() {
            let label = r["label"].as_str().unwrap();
            assert_eq!(design_letter(label), r["letter"].as_str().unwrap(), "{r}");
            assert_eq!(label_hue(label), r["hue"].as_u64().unwrap() as u32, "{r}");
            assert_eq!(design_accent(label, r["color"].as_str()), r["accent"].as_str().unwrap(), "{r}");
        }
    }
}
