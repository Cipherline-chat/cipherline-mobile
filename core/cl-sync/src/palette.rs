//! "Match my banner / avatar": a profile theme taken from an image, entirely on this device —
//! desktop `utils/palette.ts`. The platform decodes the (already decrypted) picture, scales it to a
//! small RGBA buffer (~64 px on the long side) and hands the pixels here; they are clustered in
//! OKLab (perceptual) and scored for a theme: a primary that is both present and alive, never
//! near-black / near-white, and the best partner for it (a clearly different hue, or for a
//! one-colour image a different lightness of the same hue). Colours are lifted into a band that
//! reads on the card's dark navy (OKLCH L 0.58..0.86). The card's text contrast is guaranteed
//! separately by the theme tint cap, so any proposal here is safe to apply.

#[derive(Clone, Debug, PartialEq)]
pub struct Swatch { pub hex: String, pub weight: f64, pub l: f64, pub c: f64, pub h: f64 }

type V3 = [f64; 3];

fn to_lin(c: f64) -> f64 { let s = c / 255.0; if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) } }
fn from_lin(c: f64) -> f64 { if c <= 0.0031308 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 } }

pub fn rgb_to_oklab(r: f64, g: f64, b: f64) -> V3 {
    let (lr, lg, lb) = (to_lin(r), to_lin(g), to_lin(b));
    let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
    let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

fn oklab_to_rgb(l_: f64, a: f64, b: f64) -> V3 {
    let l = (l_ + 0.3963377774 * a + 0.2158037573 * b).powi(3);
    let m = (l_ - 0.1055613458 * a - 0.0638541728 * b).powi(3);
    let s = (l_ - 0.0894841775 * a - 1.2914855480 * b).powi(3);
    [
        from_lin(4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s),
        from_lin(-1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s),
        from_lin(-0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s),
    ]
}

fn in_gamut(c: &V3) -> bool { c.iter().all(|v| (-0.0005..=1.0005).contains(v)) }
fn hex2(v: f64) -> String { format!("{:02x}", (v.clamp(0.0, 1.0) * 255.0).round() as u8) }

/// OKLCH → `#rrggbb`, reducing chroma until it fits sRGB (keeps hue and lightness).
pub fn oklch_to_hex(l: f64, c: f64, h: f64) -> String {
    let rad = h.to_radians();
    let mut c = c;
    let mut rgb = oklab_to_rgb(l, c * rad.cos(), c * rad.sin());
    for _ in 0..24 {
        if in_gamut(&rgb) { break; }
        c *= 0.9;
        rgb = oklab_to_rgb(l, c * rad.cos(), c * rad.sin());
    }
    format!("#{}{}{}", hex2(rgb[0]), hex2(rgb[1]), hex2(rgb[2]))
}

fn d2(p: &V3, q: &V3) -> f64 { (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2) }

/// Cluster RGBA pixels into at most `k` swatches, heaviest first. Deterministic: seeds are the most
/// common coarse bucket, then the farthest points from the seeds so far.
pub fn palette_from_pixels(rgba: &[u8], k: usize, iterations: usize) -> Vec<Swatch> {
    let mut pts: Vec<V3> = Vec::new();
    for px in rgba.chunks_exact(4) {
        if px[3] < 200 { continue; }
        pts.push(rgb_to_oklab(px[0] as f64, px[1] as f64, px[2] as f64));
    }
    if pts.is_empty() { return vec![]; }

    // Seed 1: the centre of the most populated coarse bucket (BTreeMap: deterministic ties).
    let mut buckets: std::collections::BTreeMap<(i64, i64, i64), (usize, V3)> = Default::default();
    for p in &pts {
        let key = ((p[0] * 8.0).round() as i64, (p[1] * 16.0).round() as i64, (p[2] * 16.0).round() as i64);
        let e = buckets.entry(key).or_insert((0, [0.0; 3]));
        e.0 += 1; e.1[0] += p[0]; e.1[1] += p[1]; e.1[2] += p[2];
    }
    let mut best = (0usize, [0.0f64; 3]);
    for bk in buckets.values() { if bk.0 > best.0 { best = *bk; } }
    let n = best.0 as f64;
    let mut centres: Vec<V3> = vec![[best.1[0] / n, best.1[1] / n, best.1[2] / n]];
    while centres.len() < k.min(pts.len()) {
        let (mut far, mut fd) = (pts[0], -1.0f64);
        for p in &pts {
            let m = centres.iter().map(|c| d2(p, c)).fold(f64::INFINITY, f64::min);
            if m > fd { fd = m; far = *p; }
        }
        if fd < 1e-6 { break; }
        centres.push(far);
    }

    let mut assign = vec![0usize; pts.len()];
    for _ in 0..iterations {
        for (i, p) in pts.iter().enumerate() {
            let (mut bi, mut bd) = (0, f64::INFINITY);
            for (c, ctr) in centres.iter().enumerate() { let d = d2(p, ctr); if d < bd { bd = d; bi = c; } }
            assign[i] = bi;
        }
        let mut sum = vec![[0.0f64; 4]; centres.len()];
        for (i, p) in pts.iter().enumerate() { let s = &mut sum[assign[i]]; s[0] += p[0]; s[1] += p[1]; s[2] += p[2]; s[3] += 1.0; }
        for (c, s) in sum.iter().enumerate() { if s[3] > 0.0 { centres[c] = [s[0] / s[3], s[1] / s[3], s[2] / s[3]]; } }
    }
    let mut counts = vec![0usize; centres.len()];
    for a in &assign { counts[*a] += 1; }

    let mut out: Vec<Swatch> = centres.iter().enumerate().map(|(i, c)| {
        let chroma = c[1].hypot(c[2]);
        let h = (c[2].atan2(c[1]).to_degrees() + 360.0) % 360.0;
        Swatch { hex: oklch_to_hex(c[0], chroma, h), weight: counts[i] as f64 / pts.len() as f64, l: c[0], c: chroma, h }
    }).filter(|s| s.weight > 0.0).collect();
    out.sort_by(|a, b| b.weight.partial_cmp(&a.weight).unwrap_or(std::cmp::Ordering::Equal));
    out
}

fn hue_dist(a: f64, b: f64) -> f64 { let d = (a - b).abs() % 360.0; if d > 180.0 { 360.0 - d } else { d } }

/// Lift a colour into the band that reads on the dark card (OKLCH L 0.58..0.86), keeping hue and chroma.
pub fn displayable(l: f64, c: f64, h: f64) -> String { oklch_to_hex(l.clamp(0.58, 0.86), c.min(0.32), h) }

fn primary_score(s: &Swatch) -> f64 {
    let light_penalty = if s.l < 0.22 || s.l > 0.94 { 0.25 } else { 1.0 };
    s.weight.powf(0.55) * (0.15 + s.c.min(0.3) * 5.0) * light_penalty
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThemeProposal { pub primary: String, pub accent: String }

/// Up to `max` distinct theme proposals from a palette, best first (desktop `themesFromPalette`).
pub fn themes_from_palette(palette: &[Swatch], max: usize) -> Vec<ThemeProposal> {
    if palette.is_empty() { return vec![]; }
    let mut ranked: Vec<&Swatch> = palette.iter().collect();
    ranked.sort_by(|a, b| primary_score(b).partial_cmp(&primary_score(a)).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<ThemeProposal> = vec![];
    let push = |p: ThemeProposal, out: &mut Vec<ThemeProposal>| {
        if p.primary == p.accent || out.contains(&p) { return; }
        out.push(p);
    };
    for prim in ranked {
        if out.len() >= max { break; }
        let mut partners: Vec<(&Swatch, f64)> = palette.iter().filter(|s| !std::ptr::eq(*s, prim)).map(|s| {
            let hue = if s.c < 0.03 || prim.c < 0.03 { 0.4 } else { (hue_dist(s.h, prim.h) / 70.0).min(1.0) };
            let apart = if (s.l - prim.l).abs() > 0.05 || hue_dist(s.h, prim.h) > 25.0 { 1.0 } else { 0.3 };
            (s, hue * (0.2 + s.c.min(0.3) * 4.0) * s.weight.powf(0.3) * apart)
        }).collect();
        partners.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        if let Some((p, score)) = partners.first() {
            if *score > 0.02 { push(ThemeProposal { primary: displayable(prim.l, prim.c, prim.h), accent: displayable(p.l, p.c, p.h) }, &mut out); }
        }
        // A tonal pair from the same colour (always available; good for near one-colour images).
        push(ThemeProposal { primary: displayable(prim.l.max(0.72), prim.c, prim.h), accent: oklch_to_hex(0.5, prim.c.min(0.2), prim.h) }, &mut out);
    }
    out.truncate(max);
    out
}

/// Distinct displayable colours from a palette, for the picker's "From your banner" row.
pub fn suggested_colours(palette: &[Swatch], max: usize) -> Vec<String> {
    let mut ranked: Vec<&Swatch> = palette.iter().collect();
    ranked.sort_by(|a, b| primary_score(b).partial_cmp(&primary_score(a)).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<String> = vec![];
    for s in ranked {
        let hex = displayable(s.l, s.c, s.h);
        if !out.contains(&hex) { out.push(hex); }
        if out.len() >= max { break; }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(rgb: [u8; 3], n: usize) -> Vec<u8> { (0..n).flat_map(|_| [rgb[0], rgb[1], rgb[2], 255]).collect() }

    #[test]
    fn two_colour_image_gives_two_clusters_and_a_themed_pair() {
        let mut data = px([220, 40, 60], 300);
        data.extend(px([40, 90, 220], 200));
        let pal = palette_from_pixels(&data, 6, 10);
        assert_eq!(pal.len(), 2);
        assert!(pal[0].weight > pal[1].weight);
        let themes = themes_from_palette(&pal, 4);
        assert!(!themes.is_empty());
        let t = &themes[0];
        assert_ne!(t.primary, t.accent);
        for t in &themes { assert!(t.primary.len() == 7 && t.accent.len() == 7 && t.primary.starts_with('#')); }
    }

    #[test]
    fn one_colour_and_transparent_images() {
        let pal = palette_from_pixels(&px([30, 160, 120], 100), 6, 10);
        assert_eq!(pal.len(), 1);
        // A one-colour image still gets a (tonal) proposal.
        assert_eq!(themes_from_palette(&pal, 4).len(), 1);
        // Transparent pixels carry no colour.
        let clear: Vec<u8> = (0..50).flat_map(|_| [10, 10, 10, 0]).collect();
        assert!(palette_from_pixels(&clear, 6, 10).is_empty());
        assert!(themes_from_palette(&[], 4).is_empty());
    }

    #[test]
    fn displayable_stays_in_the_readable_band_and_is_deterministic() {
        let dark = displayable(0.1, 0.1, 200.0);
        let (lo, hi) = (oklch_to_hex(0.58, 0.1, 200.0), oklch_to_hex(0.86, 0.1, 200.0));
        assert_ne!(dark, hi);
        assert_eq!(dark, lo);
        let mut data = px([220, 40, 60], 120);
        data.extend(px([40, 220, 90], 90));
        data.extend(px([250, 220, 30], 40));
        assert_eq!(themes_from_palette(&palette_from_pixels(&data, 6, 10), 4), themes_from_palette(&palette_from_pixels(&data, 6, 10), 4));
        let s = suggested_colours(&palette_from_pixels(&data, 6, 10), 6);
        assert!(!s.is_empty() && s.iter().all(|h| h.len() == 7));
    }

    #[test]
    fn oklch_round_trip_of_pure_colours() {
        let [l, a, b] = rgb_to_oklab(255.0, 0.0, 0.0);
        let h = (b.atan2(a).to_degrees() + 360.0) % 360.0;
        assert_eq!(oklch_to_hex(l, a.hypot(b), h), "#ff0000");
    }
}
