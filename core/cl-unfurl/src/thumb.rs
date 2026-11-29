//! Link-preview thumbnails: decode → re-encode on the SENDER (desktop `src/utils/linkEmbeds/thumb.ts`).
//!
//! The image a page names is untrusted bytes from the internet. Before it goes into a message it is decoded and a NEW
//! WebP is encoded from the pixels. That drops everything that is not pixels: EXIF / GPS / XMP / ICC text, comments,
//! trailing data, and any payload aimed at a decoder bug on the receiving side (receivers only ever decode our own
//! encoder's output). Animated GIFs become their first frame. The result is at most [`THUMB_MAX_BYTES`], scaled down to
//! what a card shows at 2x.
//!
//! Decoding untrusted images is bounded BEFORE any pixel buffer is allocated: the format is sniffed from the magic
//! numbers (never the declared type), the header's dimensions are read first and refused above [`MAX_SIDE`] per side or
//! [`MAX_PIXELS`] in all, and the decoder runs under an allocation limit.
use std::io::Cursor;

use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use webp_animation::{Encoder, EncoderOptions, EncodingConfig, EncodingType, LossyEncodingConfig};

/// Longest edge of a re-encoded thumbnail (an Island hero is 460 px wide; 2x for HiDPI).
pub const THUMB_MAX_EDGE: u32 = 920;
/// An author's picture: drawn at 34 px, so 128 px is plenty (and rides inline).
pub const AVATAR_MAX_EDGE: u32 = 128;
/// A site's icon on a web card (its favicon): drawn at 16-32 px, so 64 px (2x) is plenty, and rides inline.
pub const SITE_ICON_MAX_EDGE: u32 = 64;
/// A page SNAPSHOT (1200x675): kept at its size, the YouTube-like big picture.
pub const SNAPSHOT_MAX_EDGE: u32 = 1200;
/// A thumbnail after the sender's re-encode (shared `LINK_EMBED_THUMB_MAX_BYTES`).
pub const THUMB_MAX_BYTES: usize = 150 * 1024;
/// Thumbnails up to this size ride inline (`inline_b64`) instead of as an attachment.
pub const INLINE_MAX_BYTES: usize = 12 * 1024;
/// Most pixels a source image may have (a 16 MP photo is 64 MB as RGBA; a phone can afford that, a bomb cannot).
pub const MAX_PIXELS: u64 = 16_000_000;
pub const MAX_SIDE: u32 = 8192;
const MAX_ALLOC: u64 = 96 * 1024 * 1024;
const QUALITIES: [f32; 5] = [82.0, 72.0, 60.0, 50.0, 40.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Encoded {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    /// The picture is one flat colour / near-black / near-white (desktop `isFlatPicture`): Medal's og:image is the clip's FIRST frame, black
    /// for every clip that fades in. A flat picture counts as no picture.
    pub flat: bool,
    /// The sender-drawn designed card picture (desktop `designedThumb`), not a picture of the page or video.
    pub designed: bool,
}

/// Mean and standard deviation of the luma of a picture (0-255), from a coarse sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Luma { pub mean: f64, pub std: f64 }

/// Luma stats of RGBA pixels, sampled on a grid of at most ~32x18 points (desktop `lumaStats` over a 32x18 draw).
pub fn luma_stats(rgba: &[u8], w: u32, h: u32) -> Option<Luma> {
    if w == 0 || h == 0 || rgba.len() as u64 != (w as u64) * (h as u64) * 4 { return None; }
    let (gx, gy) = (w.min(32), h.min(18));
    let (mut sum, mut sum2, mut n) = (0f64, 0f64, 0f64);
    for j in 0..gy {
        let y = ((j as u64 * 2 + 1) * h as u64 / (gy as u64 * 2)) as usize;
        for i in 0..gx {
            let x = ((i as u64 * 2 + 1) * w as u64 / (gx as u64 * 2)) as usize;
            let o = (y * w as usize + x) * 4;
            // A transparent pixel counts as black, like a canvas read over nothing.
            let a = rgba[o + 3] as f64 / 255.0;
            let l = (0.2126 * rgba[o] as f64 + 0.7152 * rgba[o + 1] as f64 + 0.0722 * rgba[o + 2] as f64) * a;
            sum += l; sum2 += l * l; n += 1.0;
        }
    }
    let mean = sum / n;
    Some(Luma { mean, std: (sum2 / n - mean * mean).max(0.0).sqrt() })
}

/// Desktop `isFlatPicture`: no detail, or (near) black / white.
pub fn is_flat(s: Luma) -> bool { s.std < 6.0 || s.mean < 14.0 || s.mean > 245.0 }

/// Desktop `pictureScore`: detail, discounted when very dark or bright. Higher is better.
pub fn picture_score(s: Luma) -> f64 {
    if is_flat(s) { return s.std / 100.0; }
    let exposure = if s.mean < 32.0 || s.mean > 228.0 { 0.4 } else { 1.0 };
    s.std * exposure + s.mean / 64.0
}

/// The real format of image bytes from their magic numbers (never the declared type).
pub fn sniff_mime(b: &[u8]) -> Option<&'static str> {
    if b.len() >= 8 && b[..8] == [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a] { return Some("image/png"); }
    if b.len() >= 3 && b[..3] == [0xff, 0xd8, 0xff] { return Some("image/jpeg"); }
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some("image/webp"); }
    if b.len() >= 6 && &b[..4] == b"GIF8" { return Some("image/gif"); }
    if b.len() >= 12 && &b[4..8] == b"ftyp" && &b[8..11] == b"avi" { return Some("image/avif"); }
    None
}

/// Target size: fit inside `max_edge * scale`, never upscale.
pub fn fit_size(w: u32, h: u32, scale: f32, max_edge: u32) -> (u32, u32) {
    let edge = ((max_edge as f32 * scale).round() as u32).max(1);
    let k = (edge as f32 / w.max(h) as f32).min(1.0);
    (((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1))
}

fn format_of(mime: &str) -> Option<ImageFormat> {
    match mime { "image/png" => Some(ImageFormat::Png), "image/jpeg" => Some(ImageFormat::Jpeg), "image/webp" => Some(ImageFormat::WebP), "image/gif" => Some(ImageFormat::Gif), _ => None }
}

/// Header dimensions without decoding any pixels; None when the image is unreadable or beyond the bounds.
pub fn bounded_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let fmt = format_of(sniff_mime(bytes)?)?;
    let (w, h) = ImageReader::with_format(Cursor::new(bytes), fmt).into_dimensions().ok()?;
    (w > 0 && h > 0 && w <= MAX_SIDE && h <= MAX_SIDE && (w as u64) * (h as u64) <= MAX_PIXELS).then_some((w, h))
}

fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    bounded_dimensions(bytes)?;
    let fmt = format_of(sniff_mime(bytes)?)?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    let mut dec = ImageReader::with_format(Cursor::new(bytes), fmt).into_decoder().ok()?;
    dec.set_limits(limits).ok()?;
    let orient = dec.orientation().ok()?;
    let mut img = DynamicImage::from_decoder(dec).ok()?;
    img.apply_orientation(orient);
    Some(img)
}

fn encode_webp(rgba: &[u8], w: u32, h: u32, quality: f32) -> Option<Vec<u8>> {
    let opts = EncoderOptions {
        encoding_config: Some(EncodingConfig { encoding_type: EncodingType::Lossy(LossyEncodingConfig::default()), quality, method: 4 }),
        ..Default::default()
    };
    let mut enc = Encoder::new_with_options((w, h), opts).ok()?;
    enc.add_frame(rgba, 0).ok()?;
    Some(enc.finalize(0).ok()?.to_vec())
}

/// Bytes from the unfurler → a fresh WebP within the cap, or None (not an image we decode, too big, or it will not fit).
/// Never panics on hostile input.
pub fn reencode(bytes: &[u8], max_edge: u32) -> Option<Encoded> {
    // A site's .ico (a favicon) is a container of bitmaps / PNGs: the decoder picks its biggest picture.
    let img = if bytes.len() >= 6 && bytes[..4] == [0, 0, 1, 0] { decode_ico(bytes)? } else { decode(bytes)? };
    ladder(&img, max_edge)
}

/// A page snapshot (`crate::snapshot`): raw RGBA pixels (`w` x `h`) → a fresh WebP at most `max_edge` on its long side. Bounded like every decode.
pub fn reencode_rgba(rgba: Vec<u8>, w: u32, h: u32, max_edge: u32) -> Option<Encoded> {
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || (w as u64) * (h as u64) > MAX_PIXELS || rgba.len() as u64 != (w as u64) * (h as u64) * 4 { return None; }
    let img = DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, rgba)?);
    ladder(&img, max_edge)
}

fn decode_ico(bytes: &[u8]) -> Option<DynamicImage> {
    // Header dimensions first (bounded like any image), then the biggest picture inside.
    let mut dec = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Ico).into_decoder().ok()?;
    let (w, h) = dec.dimensions();
    if w == 0 || h == 0 || w > 256 || h > 256 { return None; }
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    dec.set_limits(limits).ok()?;
    DynamicImage::from_decoder(dec).ok()
}

fn ladder(img: &DynamicImage, max_edge: u32) -> Option<Encoded> {
    let (sw, sh) = (img.width(), img.height());
    for scale in [1.0f32, 0.75, 0.5] {
        let (w, h) = fit_size(sw, sh, scale, max_edge);
        let resized = if (w, h) == (sw, sh) { img.clone() } else { img.resize_exact(w, h, image::imageops::FilterType::Triangle) };
        let rgba = resized.to_rgba8();
        let flat = luma_stats(rgba.as_raw(), w, h).is_some_and(is_flat);
        for q in QUALITIES {
            let out = encode_webp(rgba.as_raw(), w, h, q)?;
            if out.len() <= THUMB_MAX_BYTES { return Some(Encoded { bytes: out, mime: "image/webp", width: w, height: h, flat, designed: false }); }
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use image::{codecs::png::PngEncoder, ExtendedColorType, ImageEncoder};

    pub fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut raw = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h { for x in 0..w { raw.extend_from_slice(&f(x, y)); } }
        let mut out = Vec::new();
        PngEncoder::new(&mut out).write_image(&raw, w, h, ExtendedColorType::Rgba8).unwrap();
        out
    }

    /// A PNG whose header CLAIMS these dimensions (the pixel data is not there): what a decompression bomb looks like.
    fn lying_png(w: u32, h: u32) -> Vec<u8> {
        let mut real = png(2, 2, |_, _| [1, 2, 3, 255]);
        real[16..20].copy_from_slice(&w.to_be_bytes());
        real[20..24].copy_from_slice(&h.to_be_bytes());
        // The IHDR chunk's CRC must match or the header is refused for the wrong reason.
        let mut crc: u32 = 0xffff_ffff;
        for b in &real[12..29] {
            crc ^= *b as u32;
            for _ in 0..8 { crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 }; }
        }
        real[29..33].copy_from_slice(&(!crc).to_be_bytes());
        real
    }

    #[test]
    fn a_photo_becomes_a_small_exif_free_webp_scaled_to_the_card() {
        let src = png(2000, 1000, |x, y| [(x / 8) as u8, (y / 4) as u8, ((x ^ y) / 3) as u8, 255]);
        let e = reencode(&src, THUMB_MAX_EDGE).unwrap();
        assert_eq!((e.mime, e.width, e.height), ("image/webp", 920, 460));
        assert!(e.bytes.len() <= THUMB_MAX_BYTES);
        assert_eq!(sniff_mime(&e.bytes), Some("image/webp"));
        // Re-decoding our own output works, and it carries no EXIF / XMP / ICC chunk.
        let back = decode(&e.bytes).unwrap();
        assert_eq!((back.width(), back.height()), (920, 460));
        for chunk in [b"EXIF".as_slice(), b"XMP ", b"ICCP"] { assert!(!e.bytes.windows(4).any(|w| w == chunk), "{}", String::from_utf8_lossy(chunk)); }
    }

    #[test]
    fn a_small_image_is_never_upscaled_and_an_avatar_is_cut_to_128() {
        let small = png(100, 60, |x, _| [x as u8, 0, 0, 255]);
        assert_eq!((reencode(&small, THUMB_MAX_EDGE).unwrap().width, reencode(&small, THUMB_MAX_EDGE).unwrap().height), (100, 60));
        let big = png(600, 600, |x, y| [x as u8, y as u8, 9, 255]);
        let a = reencode(&big, AVATAR_MAX_EDGE).unwrap();
        assert_eq!((a.width, a.height), (128, 128));
        assert!(a.bytes.len() <= INLINE_MAX_BYTES, "a 128 px avatar rides inline: {} bytes", a.bytes.len());
    }

    #[test]
    fn hostile_images_are_refused_before_any_pixel_buffer_exists() {
        // Claimed dimensions over the pixel budget, and over the per-side cap: refused from the header alone.
        assert!(reencode(&lying_png(10_000, 10), 920).is_none(), "over the side cap");
        assert!(reencode(&lying_png(5_000, 5_000), 920).is_none(), "25 MP is over the 16 MP budget");
        assert!(reencode(&lying_png(65_535, 65_535), 920).is_none());
        assert_eq!(bounded_dimensions(&lying_png(4_000, 4_000)), Some((4_000, 4_000)), "positive control: 16 MP exactly is allowed, so the refusals above are the bounds and not a bad header");
        assert_eq!(bounded_dimensions(&lying_png(8_192, 1)), Some((8_192, 1)));
        assert_eq!(bounded_dimensions(&lying_png(4_001, 4_000)), None, "one row over the pixel budget");
        assert_eq!(bounded_dimensions(&lying_png(8_193, 1)), None, "one pixel over the side cap");
        // Not an image at all, truncated, empty, an SVG, and a zero-sized claim.
        for junk in [&b""[..], b"GIF89a", b"\x89PNG\r\n\x1a\n", b"<svg xmlns='http://www.w3.org/2000/svg'/>", b"\xff\xd8\xff\xe0 not a jpeg", &[0u8; 64]] {
            assert!(reencode(junk, 920).is_none());
        }
        assert!(reencode(&lying_png(0, 5), 920).is_none());
        let mut cut = png(64, 64, |x, y| [x as u8, y as u8, 0, 255]);
        cut.truncate(cut.len() / 2);
        assert!(reencode(&cut, 920).is_none(), "truncated pixel data");
    }

    #[test]
    fn the_format_comes_from_the_magic_numbers_not_the_declared_type() {
        assert_eq!(sniff_mime(&png(2, 2, |_, _| [0, 0, 0, 255])), Some("image/png"));
        assert_eq!(sniff_mime(b"GIF89a\x01\x00"), Some("image/gif"));
        assert_eq!(sniff_mime(b"\xff\xd8\xff\xe1"), Some("image/jpeg"));
        assert_eq!(sniff_mime(b"RIFF\x00\x00\x00\x00WEBPVP8 "), Some("image/webp"));
        assert_eq!(sniff_mime(b"\x00\x00\x00\x1cftypavif"), Some("image/avif"));
        assert_eq!(sniff_mime(b"MZ\x90\x00 an executable"), None);
        assert_eq!(fit_size(3000, 1500, 0.5, 920), (460, 230));
    }

    #[test]
    fn an_animated_gif_becomes_its_first_frame() {
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, 8, 8, &[]).unwrap();
            for shade in [10u8, 200] {
                let rgb: Vec<u8> = (0..8 * 8).flat_map(|_| [shade, 0, 0]).collect();
                e.write_frame(&gif::Frame::from_rgb(8, 8, &rgb)).unwrap();
            }
        }
        let e = reencode(&out, 920).unwrap();
        assert_eq!((e.width, e.height), (8, 8));
        let back = decode(&e.bytes).unwrap().to_rgba8();
        assert!(back.get_pixel(3, 3)[0] < 100, "the first frame (dark red), not the second");
    }
}
