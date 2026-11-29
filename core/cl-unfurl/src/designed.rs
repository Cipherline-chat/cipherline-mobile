//! The designed card picture: the last step of "always a thumbnail" (desktop `src/utils/linkEmbeds/designedThumb.ts`).
//!
//! When a link gave no usable picture at all (no provider thumbnail, no og:image, no frame, no snapshot) its preview still gets
//! one: the site's icon (or its letter) on a tile, the site's name under it, on a background tinted with the page's colour (else a
//! colour derived from the site's name). Drawn from text the embed already carries; nothing is fetched. It is marked `designed`
//! so a better picture that arrives later replaces it and readers know it is not a picture of the page.
//!
//! Drawn with the Nunito faces the app already ships (SIL OFL, `assets/`), rasterized by `ab_glyph`, so both phones produce the same
//! picture. A site name in a script Nunito has no glyphs for falls back to the letter / host only.
use ab_glyph::{Font, FontRef, PxScale, ScaleFont};

use crate::thumb::{reencode_rgba, Encoded};

pub const DESIGNED_W: u32 = 640;
pub const DESIGNED_H: u32 = 360;

static EXTRA_BOLD: &[u8] = include_bytes!("../assets/Nunito_800ExtraBold.ttf");
static BOLD: &[u8] = include_bytes!("../assets/Nunito_700Bold.ttf");

/// What to draw (desktop `DesignSpec`).
pub struct DesignSpec<'a> {
    /// The site's name ("Medal", "example.com").
    pub label: &'a str,
    /// `#rrggbb` (the page's theme-color), else derived from the label.
    pub color: Option<&'a str>,
    /// The site's icon as encoded image bytes (our own re-encoded favicon), drawn on a plate.
    pub icon: Option<&'a [u8]>,
    /// A video poster: keep the middle clear for the play button (tile and name go to the lower left).
    pub play: bool,
}

/// The letter for a site: its first letter or digit ("www.bbc.com" -> B).
pub fn design_letter(label: &str) -> String {
    let clean = label.trim();
    let clean = clean.strip_prefix("www.").or_else(|| clean.strip_prefix("WWW.")).unwrap_or(clean);
    clean.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_else(|| "\u{2022}".to_owned())
}

/// A stable hue (0-359) from the label (FNV-1a), so one site always gets one colour.
pub fn label_hue(label: &str) -> u32 {
    let lower = label.to_lowercase();
    let lower = lower.strip_prefix("www.").unwrap_or(&lower);
    let mut h: u32 = 2_166_136_261;
    for ch in lower.chars() { h ^= ch as u32; h = h.wrapping_mul(16_777_619); }
    h % 360
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [u8; 3] {
    let a = s * l.min(1.0 - l);
    let f = |n: f64| { let k = (n + h / 30.0) % 12.0; let c = l - a * (-1f64).max((k - 3.0).min(9.0 - k).min(1.0)); (c * 255.0).round() as u8 };
    [f(0.0), f(8.0), f(4.0)]
}

fn parse_hex(c: &str) -> Option<[u8; 3]> {
    let b = c.strip_prefix('#')?;
    (b.len() == 6 && b.bytes().all(|x| x.is_ascii_hexdigit())).then(|| [0, 2, 4].map(|i| u8::from_str_radix(&b[i..i + 2], 16).unwrap()))
}

fn luminance(rgb: [u8; 3]) -> f64 {
    let c = rgb.map(|v| { let v = v as f64 / 255.0; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } });
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

/// The accent: the page's colour when it is a real one, else one from the label (a near-white / near-black theme colour says nothing).
pub fn design_accent(label: &str, color: Option<&str>) -> [u8; 3] {
    if let Some(rgb) = color.and_then(parse_hex) {
        let l = luminance(rgb);
        if l > 0.04 && l < 0.85 { return rgb; }
    }
    hsl_to_rgb(label_hue(label) as f64, 0.55, 0.56)
}

fn mix(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] { [0, 1, 2].map(|i| (a[i] as f64 * (1.0 - t) + b[i] as f64 * t).round() as u8) }

struct Canvas { w: u32, h: u32, px: Vec<u8> }

impl Canvas {
    fn new(w: u32, h: u32, bg: [u8; 3]) -> Self {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for _ in 0..w * h { px.extend_from_slice(&[bg[0], bg[1], bg[2], 255]); }
        Self { w, h, px }
    }
    fn blend(&mut self, x: i64, y: i64, c: [u8; 3], a: f64) {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 || a <= 0.0 { return; }
        let o = ((y as u32 * self.w + x as u32) * 4) as usize;
        let a = a.min(1.0);
        for i in 0..3 { self.px[o + i] = (self.px[o + i] as f64 * (1.0 - a) + c[i] as f64 * a).round() as u8; }
    }
    /// A rounded rectangle with a 1 px antialiased edge; `inside(x, y)` extra clip (the icon is clipped to the tile).
    fn round_rect(&mut self, x0: i64, y0: i64, w: i64, h: i64, r: f64, c: [u8; 3], alpha: f64) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let cov = round_rect_cover(x, y, x0, y0, w, h, r);
                if cov > 0.0 { self.blend(x, y, c, cov * alpha); }
            }
        }
    }
}

/// Coverage (0-1) of pixel (x, y) by a rounded rectangle, from the signed distance to its edge.
fn round_rect_cover(x: i64, y: i64, x0: i64, y0: i64, w: i64, h: i64, r: f64) -> f64 {
    let (cx, cy) = (x0 as f64 + w as f64 / 2.0, y0 as f64 + h as f64 / 2.0);
    let (px, py) = (x as f64 + 0.5 - cx, y as f64 + 0.5 - cy);
    let (hw, hh) = (w as f64 / 2.0 - r, h as f64 / 2.0 - r);
    let (qx, qy) = (px.abs() - hw, py.abs() - hh);
    let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
    (0.5 - d).clamp(0.0, 1.0)
}

/// Width of `text` at `px` (advance sum).
fn text_width(font: &FontRef<'_>, px: f32, text: &str) -> f32 {
    let sf = font.as_scaled(PxScale::from(px));
    text.chars().map(|c| sf.h_advance(font.glyph_id(c))).sum()
}

/// Draw `text` with its left edge at `x` and its vertical centre at `cy` (centre of the x-height-ish box: the glyph run's bounds).
fn draw_text(cv: &mut Canvas, font: &FontRef<'_>, px: f32, text: &str, x: f32, cy: f32, color: [u8; 3], alpha: f64) {
    let sf = font.as_scaled(PxScale::from(px));
    // Vertical: centre the cap height on `cy`.
    let base = cy + (sf.ascent() + sf.descent()) / 2.0 - sf.descent() / 2.0 - (sf.ascent() + sf.descent()) / 4.0;
    let mut pen = x;
    for c in text.chars() {
        let id = font.glyph_id(c);
        let g = id.with_scale_and_position(PxScale::from(px), ab_glyph::point(pen, base));
        if let Some(o) = font.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, cov| cv.blend(b.min.x as i64 + gx as i64, b.min.y as i64 + gy as i64, color, cov as f64 * alpha));
        }
        pen += sf.h_advance(id);
    }
}

fn fit_text(font: &FontRef<'_>, px: f32, text: &str, max: f32) -> String {
    if text_width(font, px, text) <= max { return text.to_owned(); }
    let mut chars: Vec<char> = text.chars().collect();
    while chars.len() > 1 {
        let cand: String = chars.iter().collect::<String>() + "\u{2026}";
        if text_width(font, px, &cand) <= max { return cand; }
        chars.pop();
    }
    chars.into_iter().collect()
}

/// Only the characters Nunito can draw (a missing glyph is a box).
fn drawable(font: &FontRef<'_>, s: &str) -> String { s.chars().filter(|c| font.glyph_id(*c).0 != 0 || *c == ' ').collect() }

/// The designed picture as RGBA pixels, `DESIGNED_W` x `DESIGNED_H`.
pub fn draw(spec: &DesignSpec<'_>) -> Vec<u8> {
    let (w, h) = (DESIGNED_W, DESIGNED_H);
    let heavy = FontRef::try_from_slice(EXTRA_BOLD).expect("embedded font");
    let bold = FontRef::try_from_slice(BOLD).expect("embedded font");
    let accent = design_accent(spec.label, spec.color);
    let mut letter = design_letter(spec.label);
    if drawable(&heavy, &letter).is_empty() { letter = "\u{2022}".into(); if drawable(&heavy, &letter).is_empty() { letter = "?".into(); } }
    let mut cv = Canvas::new(w, h, mix(accent, [0x10, 0x12, 0x16], 0.8));
    let hf = h as f32;
    // A large faint letter for texture (right, bleeding off the edge).
    let big = hf * 1.15;
    let lw = text_width(&heavy, big, &letter);
    draw_text(&mut cv, &heavy, big, &letter, w as f32 + hf * 0.08 - lw, hf * 0.55, accent, 0.1);

    let tile = (hf * if spec.play { 0.2 } else { 0.3 }).round() as i64;
    let font_px = hf * if spec.play { 0.07 } else { 0.075 };
    let (tx, ty) = if spec.play { ((hf * 0.09).round() as i64, (hf - hf * 0.09).round() as i64 - tile) } else { (((w as i64) - tile) / 2, (hf * 0.38).round() as i64 - tile / 2) };
    let r = tile as f64 * 0.24;
    let icon = spec.icon.and_then(|b| image::load_from_memory(b).ok());
    cv.round_rect(tx, ty, tile, tile, r, if icon.is_some() { [255, 255, 255] } else { accent }, 1.0);
    if let Some(icon) = icon {
        let inner = (tile as f64 * 0.62).round() as u32;
        let small = icon.resize(inner, inner, image::imageops::FilterType::Triangle).to_rgba8();
        let (ox, oy) = (tx + (tile - small.width() as i64) / 2, ty + (tile - small.height() as i64) / 2);
        for (x, y, p) in small.enumerate_pixels() { cv.blend(ox + x as i64, oy + y as i64, [p[0], p[1], p[2]], p[3] as f64 / 255.0); }
    } else {
        let ink = if luminance(accent) > 0.45 { [0x15, 0x17, 0x1c] } else { [255, 255, 255] };
        let px = tile as f32 * 0.56;
        let lw = text_width(&heavy, px, &letter);
        draw_text(&mut cv, &heavy, px, &letter, tx as f32 + (tile as f32 - lw) / 2.0, ty as f32 + tile as f32 / 2.0, ink, 1.0);
    }
    // The site's name.
    let label = spec.label.trim();
    let label = label.strip_prefix("www.").unwrap_or(label);
    let mut label = drawable(&bold, label);
    if label.trim().is_empty() { label = letter.clone(); }
    let white = [255, 255, 255];
    if spec.play {
        let x = tx as f32 + tile as f32 + hf * 0.045;
        let text = fit_text(&bold, font_px, &label, w as f32 - x - hf * 0.09);
        draw_text(&mut cv, &bold, font_px, &text, x, ty as f32 + tile as f32 / 2.0, white, 0.88);
    } else {
        let text = fit_text(&bold, font_px, &label, w as f32 * 0.8);
        let tw = text_width(&bold, font_px, &text);
        draw_text(&mut cv, &bold, font_px, &text, (w as f32 - tw) / 2.0, (ty + tile) as f32 + hf * 0.13, white, 0.88);
    }
    cv.px
}

/// The designed picture as a fresh WebP, marked `designed`. None only if the encoder fails.
pub fn designed_thumb(spec: &DesignSpec<'_>) -> Option<Encoded> {
    let mut e = reencode_rgba(draw(spec), DESIGNED_W, DESIGNED_H, DESIGNED_W)?;
    e.designed = true;
    Some(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::thumb::{is_flat, luma_stats};

    #[test]
    fn the_letter_hue_and_accent_are_stable_and_ignore_www() {
        assert_eq!(design_letter("www.bbc.com"), "B");
        assert_eq!(design_letter("  medal"), "M");
        assert_eq!(design_letter("123.example"), "1");
        assert_eq!(design_letter("\u{2014}\u{2014}"), "\u{2022}");
        assert_eq!(label_hue("www.Example.com"), label_hue("example.com"));
        assert_ne!(label_hue("example.com"), label_hue("example.org"));
        assert!(label_hue("anything") < 360);
    }

    #[test]
    fn a_real_theme_colour_is_kept_and_a_white_or_black_one_is_not() {
        assert_eq!(design_accent("medal", Some("#ff6600")), [255, 102, 0]);
        let derived = design_accent("medal", None);
        assert_eq!(design_accent("medal", Some("#ffffff")), derived);
        assert_eq!(design_accent("medal", Some("#000000")), derived);
        assert_eq!(design_accent("medal", Some("red")), derived, "not a #rrggbb");
    }

    #[test]
    fn the_picture_is_640x360_has_detail_and_is_marked_designed_and_small() {
        let spec = DesignSpec { label: "Medal", color: Some("#ff6600"), icon: None, play: true };
        let px = draw(&spec);
        assert_eq!(px.len(), (DESIGNED_W * DESIGNED_H * 4) as usize);
        let l = luma_stats(&px, DESIGNED_W, DESIGNED_H).unwrap();
        assert!(!is_flat(l), "{l:?}");
        let e = designed_thumb(&spec).unwrap();
        assert_eq!((e.width, e.height, e.designed, e.flat), (640, 360, true, false));
        assert!(e.bytes.len() < 30 * 1024, "{} bytes", e.bytes.len());
        // The tile and the name are not where the play button goes (the middle stays the background).
        let mid = ((DESIGNED_H / 2 * DESIGNED_W + DESIGNED_W / 2) * 4) as usize;
        let bg = mix(design_accent("Medal", Some("#ff6600")), [0x10, 0x12, 0x16], 0.8);
        assert!(px[mid].abs_diff(bg[0]) < 12 && px[mid + 1].abs_diff(bg[1]) < 12, "the middle is clear");
    }

    #[test]
    fn the_name_and_letter_really_are_drawn_a_different_site_draws_a_different_picture() {
        let a = draw(&DesignSpec { label: "example.com", color: None, icon: None, play: false });
        let b = draw(&DesignSpec { label: "example.org", color: None, icon: None, play: false });
        assert_ne!(a, b);
        // A site whose name is in a script the font lacks still gets a picture (the letter falls back to a bullet, the name to nothing then the letter).
        let cjk = draw(&DesignSpec { label: "\u{65e5}\u{672c}\u{8a9e}", color: None, icon: None, play: false });
        let l = luma_stats(&cjk, DESIGNED_W, DESIGNED_H).unwrap();
        assert!(!is_flat(l));
    }

    #[test]
    fn an_icon_goes_on_a_white_plate() {
        let icon = crate::thumb::tests::png(32, 32, |x, _| if x < 16 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
        let with = draw(&DesignSpec { label: "example.com", color: None, icon: Some(&icon), play: false });
        let without = draw(&DesignSpec { label: "example.com", color: None, icon: None, play: false });
        assert_ne!(with, without);
        // The plate's corner pixel (inside the tile, outside the 62 % icon) is white.
        let tile = (DESIGNED_H as f32 * 0.3).round() as i64;
        let (tx, ty) = ((DESIGNED_W as i64 - tile) / 2, (DESIGNED_H as f32 * 0.38).round() as i64 - tile / 2);
        let o = (((ty + tile / 2) as u32 * DESIGNED_W + (tx + 6) as u32) * 4) as usize;
        assert_eq!(&with[o..o + 3], &[255, 255, 255]);
    }

    #[test]
    fn an_undecodable_icon_leaves_the_plate_alone() {
        let px = draw(&DesignSpec { label: "example.com", color: None, icon: Some(b"not an image"), play: false });
        assert_eq!(px.len(), (DESIGNED_W * DESIGNED_H * 4) as usize);
    }

    /// Look at the pictures: `CL_DESIGNED_DUMP=/dir cargo test -p cl-unfurl --lib dump_designed -- --ignored`.
    #[test]
    #[ignore]
    fn dump_designed() {
        let Ok(dir) = std::env::var("CL_DESIGNED_DUMP") else { return };
        let icon = crate::thumb::tests::png(32, 32, |x, y| if (x / 8 + y / 8) % 2 == 0 { [255, 102, 0, 255] } else { [255, 255, 255, 255] });
        for (name, spec) in [
            ("clip-medal", DesignSpec { label: "Medal", color: Some("#ff6600"), icon: None, play: true }),
            ("card-site", DesignSpec { label: "www.example.com", color: None, icon: Some(&icon), play: false }),
            ("video-host", DesignSpec { label: "interactive-examples.mdn.mozilla.net", color: None, icon: None, play: true }),
        ] {
            image::RgbaImage::from_raw(DESIGNED_W, DESIGNED_H, draw(&spec)).unwrap().save(format!("{dir}/designed-{name}.png")).unwrap();
        }
    }
}
