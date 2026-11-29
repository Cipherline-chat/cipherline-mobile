//! Picture -> the model's 224 x 224 RGB input, the way the desktop does it (`utils/explicitBlur/client.ts` + the worker):
//!
//! 1. The type comes from the BYTES (desktop `sniffType`): PNG, JPEG, GIF, WebP. Anything else gets no verdict (fail open; the
//!    sender's picture then carries no label, exactly like a desktop that could not decode it).
//! 2. Frames: a still is one frame; an animation (GIF, animated WebP) is scored on exactly three ([`pick_frames`], desktop
//!    `pickFrameIndices`), each fully composited like a browser shows it.
//! 3. EXIF orientation is applied to JPEGs (Chrome's `createImageBitmap` default `imageOrientation: 'from-image'`).
//! 4. The frame is STRETCHED to 224 x 224 (no aspect kept, no crop: `createImageBitmap(... resizeWidth: 224, resizeHeight: 224)`),
//!    resampled premultiplied with an antialiased filter ([`Filter`], chosen by measuring against Chrome, see the hand-off), then
//!    composited on WHITE (the worker's `fillStyle = 'white'` canvas), so a transparent PNG is not read as black.
//!
//! PRIVACY: pixels in, pixels out, in memory. Nothing is logged, stored or sent.
use super::model::INPUT;
use crate::animated_crop::{self, Kind};

/// Exactly three frames per file (desktop `SHARED_ASSET_MAX_FRAMES`).
pub const MAX_FRAMES: usize = 3;
/// A still bigger than this is not decoded (a 64 MP RGBA buffer is 256 MB): no verdict.
pub const MAX_PIXELS: u64 = 64_000_000;

/// Which frame indices of an `n`-frame picture to score (desktop `pickFrameIndices`, owner decision D3a): 10 or more frames: the
/// 5th (index 4), the middle, the 5th from last (index n-5); fewer than 10: first, middle, last; de-duplicated, in order. A still
/// (or an unknown count) is frame 0.
pub fn pick_frames(n: usize) -> Vec<usize> {
    if n <= 1 { return vec![0]; }
    let mid = (n - 1) / 2;
    let raw = if n >= 10 { [4, mid, n - 5] } else { [0, mid, n - 1] };
    let mut out: Vec<usize> = Vec::with_capacity(3);
    for v in raw { if !out.contains(&v) { out.push(v); } }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageType { Png, Jpeg, Gif, Webp }

/// Desktop `sniffType`.
pub fn sniff(b: &[u8]) -> Option<ImageType> {
    if b.len() >= 8 && b[..4] == [0x89, 0x50, 0x4e, 0x47] { return Some(ImageType::Png); }
    if b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff] { return Some(ImageType::Jpeg); }
    if b.len() >= 4 && &b[..4] == b"GIF8" { return Some(ImageType::Gif); }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some(ImageType::Webp); }
    None
}

/// A decoded frame: straight (non-premultiplied) RGBA.
pub struct Rgba { pub w: usize, pub h: usize, pub px: Vec<u8> }

/// The resampling. [`Filter::DEFAULT`] is the one the app uses: [`Filter::Skia`], what Chrome's `createImageBitmap(..., {resizeQuality:
/// 'high'})` was MEASURED to do (impulse images through headless Chromium, see the hand-off): Skia's trilinear mipmapping. The others are
/// kept for the parity tool's comparison only.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Filter { Skia, Box, Triangle, CatmullRom, Mitchell, Lanczos3 }

impl Filter {
    pub const DEFAULT: Filter = Filter::Skia;
    fn support(self) -> f64 { match self { Filter::Box => 0.5, Filter::Triangle | Filter::Skia => 1.0, Filter::CatmullRom | Filter::Mitchell => 2.0, Filter::Lanczos3 => 3.0 } }
    fn eval(self, x: f64) -> f64 {
        let x = x.abs();
        match self {
            Filter::Box => if x <= 0.5 { 1.0 } else { 0.0 },
            Filter::Triangle | Filter::Skia => (1.0 - x).max(0.0),
            Filter::CatmullRom => cubic(x, 0.0, 0.5),
            Filter::Mitchell => cubic(x, 1.0 / 3.0, 1.0 / 3.0),
            Filter::Lanczos3 => if x < 1e-9 { 1.0 } else if x < 3.0 { let p = std::f64::consts::PI * x; 3.0 * p.sin() * (p / 3.0).sin() / (p * p) } else { 0.0 },
        }
    }
}

fn cubic(x: f64, b: f64, c: f64) -> f64 {
    if x < 1.0 { ((12.0 - 9.0 * b - 6.0 * c) * x * x * x + (-18.0 + 12.0 * b + 6.0 * c) * x * x + (6.0 - 2.0 * b)) / 6.0 }
    else if x < 2.0 { ((-b - 6.0 * c) * x * x * x + (6.0 * b + 30.0 * c) * x * x + (-12.0 * b - 48.0 * c) * x + (8.0 * b + 24.0 * c)) / 6.0 }
    else { 0.0 }
}

/// Per-output-pixel (first source index, weights) along one axis, PIL-style: the kernel is widened by the downscale factor so a
/// big shrink averages every source pixel it covers (no aliasing).
fn weights(src: usize, dst: usize, f: Filter) -> Vec<(usize, Vec<f64>)> {
    let scale = src as f64 / dst as f64;
    let fs = scale.max(1.0);
    let support = f.support() * fs;
    (0..dst).map(|o| {
        let center = (o as f64 + 0.5) * scale;
        let lo = ((center - support).floor().max(0.0)) as usize;
        let hi = ((center + support).ceil() as usize).min(src);
        let mut w: Vec<f64> = (lo..hi).map(|i| f.eval((i as f64 + 0.5 - center) / fs)).collect();
        let s: f64 = w.iter().sum();
        if s.abs() > 1e-12 { w.iter_mut().for_each(|v| *v /= s); } else if !w.is_empty() { let n = w.len() as f64; w.iter_mut().for_each(|v| *v = 1.0 / n); }
        (lo, w)
    }).collect()
}

/// Stretch to 224 x 224 (premultiplied), then composite on white: the model's RGB bytes.
pub fn to_input(img: &Rgba, f: Filter) -> Vec<u8> {
    if f == Filter::Skia { return skia_to_input(img); }
    let (w, h) = (img.w, img.h);
    // Premultiplied float source.
    let mut pre = vec![0f32; w * h * 4];
    for (d, s) in pre.chunks_exact_mut(4).zip(img.px.chunks_exact(4)) {
        let a = s[3] as f32 / 255.0;
        d[0] = s[0] as f32 * a; d[1] = s[1] as f32 * a; d[2] = s[2] as f32 * a; d[3] = a;
    }
    // Horizontal pass: h x INPUT.
    let wx = weights(w, INPUT, f);
    let mut mid = vec![0f32; h * INPUT * 4];
    for y in 0..h {
        let row = &pre[y * w * 4..(y + 1) * w * 4];
        for (ox, (lo, ws)) in wx.iter().enumerate() {
            let mut acc = [0f64; 4];
            for (k, wt) in ws.iter().enumerate() {
                let p = &row[(lo + k) * 4..(lo + k) * 4 + 4];
                for c in 0..4 { acc[c] += p[c] as f64 * wt; }
            }
            let o = &mut mid[(y * INPUT + ox) * 4..(y * INPUT + ox) * 4 + 4];
            for c in 0..4 { o[c] = acc[c] as f32; }
        }
    }
    // Vertical pass + white composite: out = premul + 255 * (1 - a).
    let wy = weights(h, INPUT, f);
    let mut out = vec![0u8; INPUT * INPUT * 3];
    for (oy, (lo, ws)) in wy.iter().enumerate() {
        for ox in 0..INPUT {
            let mut acc = [0f64; 4];
            for (k, wt) in ws.iter().enumerate() {
                let p = &mid[((lo + k) * INPUT + ox) * 4..((lo + k) * INPUT + ox) * 4 + 4];
                for c in 0..4 { acc[c] += p[c] as f64 * wt; }
            }
            let a = acc[3].clamp(0.0, 1.0);
            let o = &mut out[(oy * INPUT + ox) * 3..(oy * INPUT + ox) * 3 + 3];
            for c in 0..3 { o[c] = (acc[c] + 255.0 * (1.0 - a)).round().clamp(0.0, 255.0) as u8; }
        }
    }
    out
}

// ── Chrome / Skia: trilinear mipmaps (SkMipmap + SkMipmapAccessor + bilerp), measured, not guessed ──────────────────────────
//
// What headless Chromium does for `createImageBitmap(blob, {resizeWidth, resizeHeight, resizeQuality: 'high'})` (impulse
// probes at 1.34x, 2x, 2.5x, 3x, 4x, 5x, 10x down and 1.4x / 2x / 2.24x up, all reproduced exactly by this code):
//  * the picture is premultiplied 8-bit (Skia N32);
//  * mip levels are built by Skia's 2x box (`downsample_2_2`; a 1-2-1 tap on an odd axis, `downsample_3_x`), truncating;
//  * level = max(0, log2(1 / sqrt(sx * sy)) - 0.5)  (sx, sy = dst / src; "the -0.5 bias emulates GPU's sharpen mipmap", and the
//    geometric-mean scale of SK_SUPPORT_LEGACY_ANISOTROPIC_MIPMAP_SCALE);
//  * each of the two levels around it is sampled BILINEARLY at the pixel's centre (clamped edges), and the two are blended by the
//    level's fraction. An upscale (level <= 0) is plain bilinear.

/// One mip level, premultiplied 8-bit RGBA.
struct Level { w: usize, h: usize, px: Vec<u8> }

fn premul8(img: &Rgba) -> Level {
    let px = img.px.chunks_exact(4).flat_map(|p| {
        let a = p[3] as u32;
        // SkMulDiv255Round
        let m = |c: u8| { let prod = c as u32 * a + 128; ((prod + (prod >> 8)) >> 8) as u8 };
        [m(p[0]), m(p[1]), m(p[2]), p[3]]
    }).collect();
    Level { w: img.w, h: img.h, px }
}

/// The next level down (SkMipmap::Build): the tap pattern follows the PREVIOUS level's odd / even / 1 size.
fn downsample(l: &Level) -> Level {
    let (w, h) = ((l.w >> 1).max(1), (l.h >> 1).max(1));
    // Horizontal taps (offsets, weights) and vertical taps.
    let xt: &[(usize, u32)] = if l.w == 1 { &[(0, 1)] } else if l.w & 1 == 1 { &[(0, 1), (1, 2), (2, 1)] } else { &[(0, 1), (1, 1)] };
    let yt: &[(usize, u32)] = if l.h == 1 { &[(0, 1)] } else if l.h & 1 == 1 { &[(0, 1), (1, 2), (2, 1)] } else { &[(0, 1), (1, 1)] };
    let shift = (xt.iter().map(|t| t.1).sum::<u32>() * yt.iter().map(|t| t.1).sum::<u32>()).trailing_zeros();
    let (xs, ys) = (if l.w == 1 { 0 } else { 2 }, if l.h == 1 { 0 } else { 2 });
    let mut px = vec![0u8; w * h * 4];
    for y in 0..h { for x in 0..w {
        let mut acc = [0u32; 4];
        for &(dy, wy) in yt { for &(dx, wx) in xt {
            let (sx, sy) = ((x * xs + dx).min(l.w - 1), (y * ys + dy).min(l.h - 1));
            let i = (sy * l.w + sx) * 4;
            for c in 0..4 { acc[c] += l.px[i + c] as u32 * wx * wy; }
        } }
        let o = (y * w + x) * 4;
        for c in 0..4 { px[o + c] = (acc[c] >> shift) as u8; }
    } }
    Level { w, h, px }
}

/// Bilinear sample of a level at output pixel (ox, oy) of a 224 x 224 target: premultiplied floats in 0..=1.
fn bilerp(l: &Level, ox: usize, oy: usize) -> [f32; 4] {
    let u = (ox as f32 + 0.5) * (l.w as f32 / INPUT as f32) - 0.5;
    let v = (oy as f32 + 0.5) * (l.h as f32 / INPUT as f32) - 0.5;
    let (x0, y0) = (u.floor(), v.floor());
    let (fx, fy) = (u - x0, v - y0);
    let cx = |x: f32| (x.max(0.0) as usize).min(l.w - 1);
    let cy = |y: f32| (y.max(0.0) as usize).min(l.h - 1);
    let (xa, xb, ya, yb) = (cx(x0), cx(x0 + 1.0), cy(y0), cy(y0 + 1.0));
    let p = |x: usize, y: usize, c: usize| l.px[(y * l.w + x) * 4 + c] as f32 / 255.0;
    let mut out = [0f32; 4];
    for (c, o) in out.iter_mut().enumerate() {
        let top = p(xa, ya, c) * (1.0 - fx) + p(xb, ya, c) * fx;
        let bot = p(xa, yb, c) * (1.0 - fx) + p(xb, yb, c) * fx;
        *o = top * (1.0 - fy) + bot * fy;
    }
    out
}

fn skia_to_input(img: &Rgba) -> Vec<u8> {
    let base = premul8(img);
    let (sx, sy) = (INPUT as f32 / img.w as f32, INPUT as f32 / img.h as f32);
    let scale = (sx * sy).sqrt();
    let level = if scale < 1.0 { (-(scale.log2()) - 0.5).max(0.0) } else { 0.0 };
    let n = level.floor() as usize;
    let t = level - n as f32;
    let mut lower = base;
    for _ in 0..n { if lower.w == 1 && lower.h == 1 { break; } lower = downsample(&lower); }
    let upper = (t > 0.0).then(|| downsample(&lower));
    let mut out = vec![0u8; INPUT * INPUT * 3];
    for oy in 0..INPUT { for ox in 0..INPUT {
        let mut c = bilerp(&lower, ox, oy);
        if let Some(u) = &upper {
            let d = bilerp(u, ox, oy);
            for k in 0..4 { c[k] = c[k] * (1.0 - t) + d[k] * t; }
        }
        // The ImageBitmap is stored as 8-bit premultiplied, then drawn over the worker's white canvas.
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round();
        let a = q(c[3]);
        let o = (oy * INPUT + ox) * 3;
        for k in 0..3 { out[o + k] = (q(c[k]) + 255.0 - a).round().clamp(0.0, 255.0) as u8; }
    } }
    out
}

fn decode_jpeg(b: &[u8]) -> Option<Rgba> {
    use zune_jpeg::zune_core::{colorspace::ColorSpace, options::DecoderOptions};
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(zune_jpeg::zune_core::bytestream::ZCursor::new(b), DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB));
    dec.decode_headers().ok()?;
    let info = dec.info()?;
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 || (w as u64) * (h as u64) > MAX_PIXELS { return None; }
    let rgb = dec.decode().ok()?;
    if rgb.len() != w * h * 3 { return None; }
    let o = crate::photo_prep::exif_orientation(b);
    let (ow, oh) = if o >= 5 && o <= 8 { (h, w) } else { (w, h) };
    let mut px = vec![255u8; ow * oh * 4];
    for y in 0..oh { for x in 0..ow {
        let (sx, sy) = crate::photo_prep::source_of(o, w, h, x, y);
        let s = (sy * w + sx) * 3;
        let d = (y * ow + x) * 4;
        px[d..d + 3].copy_from_slice(&rgb[s..s + 3]);
    } }
    Some(Rgba { w: ow, h: oh, px })
}

fn decode_png(b: &[u8]) -> Option<Rgba> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(b));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA);
    let mut r = dec.read_info().ok()?;
    let (w, h) = (r.info().width as usize, r.info().height as usize);
    if w == 0 || h == 0 || (w as u64) * (h as u64) > MAX_PIXELS { return None; }
    let mut buf = vec![0u8; r.output_buffer_size()?];
    let fi = r.next_frame(&mut buf).ok()?;
    let data = &buf[..fi.buffer_size()];
    let px: Vec<u8> = match fi.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::GrayscaleAlpha => data.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Rgb => data.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::Indexed => return None,
    };
    (px.len() == w * h * 4).then_some(Rgba { w, h, px })
}

/// The frames to score, as model inputs (at most [`MAX_FRAMES`]). `None` when the bytes are not a picture this can read.
pub fn sample_inputs(b: &[u8], f: Filter) -> Option<Vec<Vec<u8>>> {
    sample_frames(b).map(|fr| fr.iter().map(|x| to_input(x, f)).collect())
}

/// Decoded, composited frames to score (desktop `defaultSampler`).
pub fn sample_frames(b: &[u8]) -> Option<Vec<Rgba>> {
    match sniff(b)? {
        ImageType::Jpeg => Some(vec![decode_jpeg(b)?]),
        // APNG is read as its default image (the first frame), like a still.
        ImageType::Png => Some(vec![decode_png(b)?]),
        ImageType::Gif => anim(b, Kind::Gif, animated_crop::gif_frame_count(b, usize::MAX)),
        ImageType::Webp => {
            let n = if animated_crop::webp_has_animation_bit(b) { animated_crop::webp_frame_count(b).max(1) } else { 1 };
            anim(b, Kind::Webp, n)
        }
    }
}

fn anim(b: &[u8], kind: Kind, n: usize) -> Option<Vec<Rgba>> {
    let want = pick_frames(n);
    let last = *want.last()?;
    let mut out = Vec::new();
    let mut take = |i: usize, w: u32, h: u32, fr: animated_crop::Frame| -> Result<bool, animated_crop::AnimError> {
        if want.contains(&i) { out.push(Rgba { w: w as usize, h: h as usize, px: fr.rgba }); }
        Ok(i < last)
    };
    let r = match kind { Kind::Gif => animated_crop::for_each_gif(b, last + 1, &mut take), Kind::Webp => animated_crop::for_each_webp(b, last + 1, &mut take) };
    // A file that ends early (fewer frames than its header promised) is scored on what was read.
    if r.is_err() && out.is_empty() { return None; }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_picker_matches_desktop_pick_frame_indices() {
        // Vectors from desktop sharedAssets.test.ts + the boundaries around 10.
        assert_eq!(pick_frames(0), vec![0]);
        assert_eq!(pick_frames(1), vec![0]);
        assert_eq!(pick_frames(2), vec![0, 1]);
        assert_eq!(pick_frames(3), vec![0, 1, 2]);
        assert_eq!(pick_frames(9), vec![0, 4, 8]);
        assert_eq!(pick_frames(10), vec![4, 5]);
        assert_eq!(pick_frames(11), vec![4, 5, 6]);
        assert_eq!(pick_frames(12), vec![4, 5, 7]);
        assert_eq!(pick_frames(100), vec![4, 49, 95]);
    }

    #[test]
    fn sniffs_by_magic_bytes_only() {
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), Some(ImageType::Png));
        assert_eq!(sniff(&[0xff, 0xd8, 0xff, 0xe0]), Some(ImageType::Jpeg));
        assert_eq!(sniff(b"GIF89a"), Some(ImageType::Gif));
        assert_eq!(sniff(b"RIFF\0\0\0\0WEBPVP8 "), Some(ImageType::Webp));
        assert_eq!(sniff(b"\0\0\0\x18ftypheic"), None);
        assert_eq!(sniff(b"<svg"), None);
    }

    fn solid(w: usize, h: usize, p: [u8; 4]) -> Rgba { Rgba { w, h, px: p.iter().copied().cycle().take(w * h * 4).collect() } }

    #[test]
    fn transparent_reads_as_white_and_opaque_keeps_its_colour() {
        for f in [Filter::Skia, Filter::Box, Filter::Triangle, Filter::CatmullRom, Filter::Mitchell, Filter::Lanczos3] {
            let t = to_input(&solid(500, 300, [0, 0, 0, 0]), f);
            assert!(t.iter().all(|&v| v == 255), "{f:?}");
            let o = to_input(&solid(37, 1000, [10, 200, 30, 255]), f);
            assert!(o.chunks_exact(3).all(|p| p == [10, 200, 30]), "{f:?}");
            // 50 % black over white = mid grey.
            let h = to_input(&solid(224, 224, [0, 0, 0, 128]), f);
            assert!(h.iter().all(|&v| (126..=128).contains(&v)), "{f:?}");
        }
    }

    /// Values MEASURED from headless Chromium (createImageBitmap resizeQuality 'high' -> white canvas -> getImageData) on a black
    /// W x 224 picture with one white column at x0: the non-zero outputs of row 100. The Skia path must reproduce them exactly.
    #[test]
    fn skia_resize_reproduces_chromes_measured_impulses() {
        let cases: &[(usize, usize, &[(usize, u8)])] = &[
            (448, 224, &[(112, 128)]),
            (300, 150, &[(112, 212)]),
            (560, 280, &[(112, 71)]),
            (672, 336, &[(112, 28)]),
            (672, 337, &[(112, 208)]),
            (672, 338, &[(112, 9), (113, 9)]),
            (896, 448, &[(112, 32)]),
            (896, 449, &[(112, 96)]),
            (1120, 560, &[(112, 21)]),
            (2240, 1120, &[(112, 3)]),
            (3000, 1500, &[]),
            (112, 56, &[(111, 64), (112, 191), (113, 191), (114, 64)]),
            (160, 80, &[(111, 36), (112, 219), (113, 109)]),
            (100, 50, &[(111, 71), (112, 184), (113, 212), (114, 98)]),
            (224, 112, &[(112, 255)]),
            (675, 337, &[(111, 9), (112, 9)]),
        ];
        for &(w, x0, want) in cases {
            let mut img = Rgba { w, h: 224, px: vec![0; w * 224 * 4] };
            for y in 0..224 { let i = (y * w + x0) * 4; img.px[i..i + 3].copy_from_slice(&[255, 255, 255]); }
            for p in img.px.chunks_exact_mut(4) { p[3] = 255; }
            let o = to_input(&img, Filter::Skia);
            let got: Vec<(usize, u8)> = (0..INPUT).map(|x| (x, o[(100 * INPUT + x) * 3])).filter(|&(_, v)| v > 0).collect();
            assert_eq!(got, want.to_vec(), "w {w} x0 {x0}");
        }
        // Both axes scaled (1000 x 800, one white dot at (500, 400)): Chromium gave (112,112)=14 and (112,113)=1.
        let mut img = Rgba { w: 1000, h: 800, px: vec![0; 1000 * 800 * 4] };
        for p in img.px.chunks_exact_mut(4) { p[3] = 255; }
        let i = (400 * 1000 + 500) * 4; img.px[i..i + 3].copy_from_slice(&[255, 255, 255]);
        let o = to_input(&img, Filter::Skia);
        let got: Vec<(usize, usize, u8)> = (0..INPUT * INPUT).filter(|&p| o[p * 3] > 0).map(|p| (p % INPUT, p / INPUT, o[p * 3])).collect();
        assert_eq!(got, vec![(112, 112, 14), (112, 113, 1)]);
    }

    #[test]
    fn stretches_without_cropping() {
        // Left half red, right half blue, 1000 x 10: the output's left column is red, right column blue (no crop, no letterbox).
        let mut img = solid(1000, 10, [255, 0, 0, 255]);
        for y in 0..10 { for x in 500..1000 { let i = (y * 1000 + x) * 4; img.px[i..i + 4].copy_from_slice(&[0, 0, 255, 255]); } }
        let o = to_input(&img, Filter::DEFAULT);
        assert_eq!(&o[..3], &[255, 0, 0]);
        assert_eq!(&o[(INPUT - 1) * 3..INPUT * 3], &[0, 0, 255]);
        assert_eq!(&o[((INPUT - 1) * INPUT) * 3..((INPUT - 1) * INPUT) * 3 + 3], &[255, 0, 0]);
    }

    #[test]
    fn exif_rotation_is_applied_before_the_stretch() {
        // A 2x1 JPEG-like source rotated 90deg (orientation 6) becomes 1x2: checked through source_of directly.
        assert_eq!(crate::photo_prep::source_of(6, 2, 1, 0, 0), (0, 0));
        assert_eq!(crate::photo_prep::source_of(6, 2, 1, 0, 1), (1, 0));
    }

    #[test]
    fn unreadable_bytes_give_no_frames() {
        assert!(sample_frames(b"not a picture").is_none());
        assert!(sample_frames(&[0xff, 0xd8, 0xff, 0x00, 0x01]).is_none());
        assert!(sample_frames(b"GIF89a\x01\x00").is_none());
    }
}
