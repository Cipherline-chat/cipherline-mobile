//! Cropping an ANIMATED avatar / profile banner / server icon / server banner (desktop
//! `utils/animatedCrop` + `workers/animatedCrop.worker.ts`), so an animated pick stays animated.
//!
//! Desktop: GIF or animated WebP + the cropper's frame rectangle -> every frame cropped to that
//! rectangle -> ONE animated WebP, <= 4 MiB, <= 15 s, <= 100 frames. Re-encoding strips all
//! metadata. Free for everyone (files are end-to-end encrypted; the server never sees whether an
//! upload moves, so nothing is gated). A single-frame file is NOT_ANIMATED and is cropped as a
//! still. APNG is not an animated candidate on desktop (it flattens as a PNG); this matches.
//!
//! Same numbers and wording as desktop (`utils/animatedCrop/protocol.ts`, `pipeline.ts`). The
//! pixel work is here (Rust, shared by Android and iOS): `gif` decodes GIF, libwebp's anim decoder
//! decodes animated WebP, and libwebp's anim encoder writes the lossy result.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use webp_animation::prelude::*;

/// Largest animated file the cropper reads (desktop `ANIM_CROP_INPUT_MAX_BYTES`).
pub const INPUT_MAX_BYTES: usize = 25 * 1024 * 1024;
/// The largest file a person may PICK for an avatar / banner / server image (desktop `IMAGE_MAX_BYTES`).
pub const PICK_MAX_BYTES: usize = 10 * 1024 * 1024;
/// Largest decoded frame side.
pub const SOURCE_MAX_SIDE: u32 = 4096;
/// Most source frames walked.
pub const MAX_SOURCE_FRAMES: usize = 600;
/// gif-freeze: a canvas above this is never PLAYED by the display decoder (4K UHD = 8.3 MP): the phones show its first frame instead.
pub const DISPLAY_MAX_CANVAS_PIXELS: u64 = 8_388_608;
/// gif-freeze: canvas pixels x frames the display decoder composites per loop (1080p x 192 frames: about 4 s of work on a phone). Beyond it the loop is cut short, never
/// walked in full: a 4096 x 4096 GIF of 600 frames is 10 G pixels of compositing and a 64 MB clone per frame.
pub const DISPLAY_WORK_MAX_PIXELS: u64 = 400_000_000;
/// Longest playback kept; the rest is cut.
pub const MAX_DURATION_MS: u64 = 15_000;
/// Most frames handed to the encoder.
pub const MAX_OUTPUT_FRAMES: usize = 100;
/// Smallest display time a frame keeps.
pub const MIN_FRAME_MS: u64 = 20;
/// Ceiling on the stored result.
pub const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;

/// `[frame decimation, WebP quality, size scale]`, mildest first (desktop `CROP_RUNGS`).
pub const CROP_RUNGS: [(usize, f32, f32); 8] = [
    (1, 0.82, 1.0), (1, 0.66, 1.0), (1, 0.5, 1.0),
    (2, 0.66, 0.85), (2, 0.5, 0.85),
    (3, 0.5, 0.7), (3, 0.4, 0.7),
    (4, 0.4, 0.55),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimErrorCode { NotAnimated, NotAnImage, InputTooLarge, ImageTooLarge, TooComplex, Unsupported, Cancelled }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnimError { pub code: AnimErrorCode, pub message: String }
impl std::fmt::Display for AnimError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.message) }
}
fn aerr(code: AnimErrorCode, m: impl Into<String>) -> AnimError { AnimError { code, message: m.into() } }

#[derive(Debug, Clone)]
pub struct Cropped {
    pub bytes: Vec<u8>,
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// The source ran past the duration / frame cap and was cut.
    pub trimmed: bool,
}

/// The crop frame as FRACTIONS of the source image's own size (0..1), so the UI never has to know
/// what size the decoder used.
#[derive(Debug, Clone, Copy)]
pub struct CropFrac { pub x0: f64, pub y0: f64, pub x1: f64, pub y1: f64 }

// ── progress / cancel (one crop at a time; the dialog is modal) ───────────────────────────────────

static PROGRESS: AtomicU32 = AtomicU32::new(0);
static CANCEL: AtomicBool = AtomicBool::new(false);
#[cfg(test)]
static TEST_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// 0.0 ..= 1.0 of the running crop.
pub fn progress() -> f64 { PROGRESS.load(Ordering::Relaxed) as f64 / 1000.0 }
/// Ask the running crop to stop (it answers `Cancelled`).
pub fn cancel() { CANCEL.store(true, Ordering::Relaxed); }
fn report(f: f64) { PROGRESS.store((f.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed); }
fn check_cancel() -> Result<(), AnimError> {
    if CANCEL.load(Ordering::Relaxed) { Err(aerr(AnimErrorCode::Cancelled, "Cancelled")) } else { Ok(()) }
}

// ── format sniffing ───────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Gif, Webp }

/// GIF or WebP from the magic bytes (the declared type is only ever a claim).
pub fn sniff(b: &[u8]) -> Option<Kind> {
    if b.len() >= 6 && (b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) { return Some(Kind::Gif); }
    if b.len() >= 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" { return Some(Kind::Webp); }
    None
}

/// WebP: RIFF....WEBP then a VP8X chunk whose flags byte has the animation bit (0x02).
pub fn webp_has_animation_bit(b: &[u8]) -> bool {
    b.len() >= 21 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" && &b[12..16] == b"VP8X" && b[20] & 0x02 != 0
}

/// Would this picture MOVE? An animated WebP, or a GIF with at least two frames. (Desktop's sniff
/// calls every GIF a candidate and falls back when the worker finds one frame; counting here
/// reaches the same place without the round trip.)
pub fn is_animated(b: &[u8]) -> bool {
    match sniff(b) {
        Some(Kind::Webp) => webp_has_animation_bit(b),
        Some(Kind::Gif) => gif_frame_count(b, 2) >= 2,
        None => false,
    }
}

pub(crate) fn gif_frame_count(b: &[u8], stop_at: usize) -> usize {
    let mut o = gif::DecodeOptions::new();
    o.set_color_output(gif::ColorOutput::Indexed);
    let Ok(mut d) = o.read_info(b) else { return 0 };
    let mut n = 0;
    while n < stop_at {
        match d.next_frame_info() { Ok(Some(_)) => n += 1, _ => break }
    }
    n
}

// ── size ──────────────────────────────────────────────────────────────────────────────────────────

/// Pixel size an animated crop is stored at: the still preset capped to 320 px (square) / 800 px
/// (wide) (desktop `animatedOutputSize`).
pub fn animated_output_size(out_w: u32, out_h: u32) -> (u32, u32) {
    let max_long = if out_w as f64 / out_h as f64 >= 1.6 { 800.0 } else { 320.0 };
    let k = (max_long / out_w.max(out_h) as f64).min(1.0);
    (((out_w as f64 * k).round() as u32).max(1), ((out_h as f64 * k).round() as u32).max(1))
}

/// How many source frames to step between kept ones so at most `max_out` are kept.
pub fn keep_stride(frame_count: usize, max_out: usize) -> usize { frame_count.div_ceil(max_out).max(1) }

// ── pixels ────────────────────────────────────────────────────────────────────────────────────────

/// Resample the rectangle `(sx, sy, sw, sh)` (source pixels, may be fractional) of an RGBA image to
/// `ow x oh`: area-weighted averaging when shrinking, bilinear when enlarging. Colour is averaged
/// premultiplied, so a transparent edge never bleeds its (invisible) colour in.
pub fn resample(src: &[u8], w: u32, h: u32, sx: f64, sy: f64, sw: f64, sh: f64, ow: u32, oh: u32) -> Vec<u8> {
    let (w, h) = (w as usize, h as usize);
    let mut out = vec![0u8; ow as usize * oh as usize * 4];
    let (fx, fy) = (sw / ow as f64, sh / oh as f64);
    let px = |x: usize, y: usize| -> [f64; 4] {
        let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
        let a = src[i + 3] as f64 / 255.0;
        [src[i] as f64 * a, src[i + 1] as f64 * a, src[i + 2] as f64 * a, a]
    };
    for oy in 0..oh as usize {
        for ox in 0..ow as usize {
            let mut acc = [0.0f64; 4];
            if fx > 1.0 || fy > 1.0 {
                let (x0, x1) = (sx + ox as f64 * fx, sx + (ox + 1) as f64 * fx);
                let (y0, y1) = (sy + oy as f64 * fy, sy + (oy + 1) as f64 * fy);
                let mut wsum = 0.0;
                let (ix0, ix1) = (x0.floor().max(0.0) as usize, (x1.ceil() as usize).min(w));
                let (iy0, iy1) = (y0.floor().max(0.0) as usize, (y1.ceil() as usize).min(h));
                for yy in iy0..iy1 {
                    let wy = (y1.min(yy as f64 + 1.0) - y0.max(yy as f64)).max(0.0);
                    for xx in ix0..ix1 {
                        let wx = (x1.min(xx as f64 + 1.0) - x0.max(xx as f64)).max(0.0);
                        let wgt = wx * wy;
                        if wgt <= 0.0 { continue; }
                        let p = px(xx, yy);
                        for c in 0..4 { acc[c] += p[c] * wgt; }
                        wsum += wgt;
                    }
                }
                if wsum > 0.0 { for c in &mut acc { *c /= wsum; } }
            } else {
                let cx = (sx + (ox as f64 + 0.5) * fx - 0.5).clamp(0.0, (w - 1) as f64);
                let cy = (sy + (oy as f64 + 0.5) * fy - 0.5).clamp(0.0, (h - 1) as f64);
                let (x0, y0) = (cx.floor() as usize, cy.floor() as usize);
                let (tx, ty) = (cx - x0 as f64, cy - y0 as f64);
                let (p00, p10, p01, p11) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
                for c in 0..4 { acc[c] = (p00[c] * (1.0 - tx) + p10[c] * tx) * (1.0 - ty) + (p01[c] * (1.0 - tx) + p11[c] * tx) * ty; }
            }
            let o = (oy * ow as usize + ox) * 4;
            let a = acc[3];
            if a > 0.0 {
                for c in 0..3 { out[o + c] = (acc[c] / a).round().clamp(0.0, 255.0) as u8; }
            }
            out[o + 3] = (a * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}

// ── frame sources ─────────────────────────────────────────────────────────────────────────────────

/// One decoded, fully composited source frame.
pub(crate) struct Frame { pub(crate) rgba: Vec<u8>, pub(crate) dur_ms: u64 }

/// Walk the frames of a GIF, compositing onto the logical screen (disposal honoured).
pub(crate) fn for_each_gif(bytes: &[u8], limit: usize, mut f: impl FnMut(usize, u32, u32, Frame) -> Result<bool, AnimError>) -> Result<(u32, u32, usize), AnimError> {
    let mut o = gif::DecodeOptions::new();
    o.set_color_output(gif::ColorOutput::RGBA);
    let mut d = o.read_info(bytes).map_err(|_| aerr(AnimErrorCode::NotAnImage, "That animation could not be read."))?;
    let (w, h) = (d.width() as u32, d.height() as u32);
    if w == 0 || h == 0 { return Err(aerr(AnimErrorCode::NotAnImage, "That picture is empty.")); }
    if w > SOURCE_MAX_SIDE || h > SOURCE_MAX_SIDE { return Err(aerr(AnimErrorCode::ImageTooLarge, format!("That animation is bigger than {SOURCE_MAX_SIDE} px on a side."))); }
    let mut canvas = vec![0u8; w as usize * h as usize * 4];
    let mut walked = 0usize;
    loop {
        if walked >= limit { break; }
        let fr = match d.read_next_frame() { Ok(Some(fr)) => fr, Ok(None) => break, Err(_) => {
            if walked == 0 { return Err(aerr(AnimErrorCode::NotAnImage, "That animation could not be read.")); } else { break; }
        } };
        let before = if fr.dispose == gif::DisposalMethod::Previous { Some(canvas.clone()) } else { None };
        let (fl, ft, fw, fh) = (fr.left as usize, fr.top as usize, fr.width as usize, fr.height as usize);
        for y in 0..fh {
            let cy = ft + y;
            if cy >= h as usize { break; }
            for x in 0..fw {
                let cx = fl + x;
                if cx >= w as usize { break; }
                let s = (y * fw + x) * 4;
                if fr.buffer[s + 3] == 0 { continue; } // transparent: the screen shows through
                let t = (cy * w as usize + cx) * 4;
                canvas[t..t + 4].copy_from_slice(&fr.buffer[s..s + 4]);
            }
        }
        // Browsers show a 0 / <= 10 ms GIF delay as 100 ms.
        let cs = fr.delay as u64;
        let dur_ms = if cs <= 1 { 100 } else { cs * 10 };
        let keep_going = f(walked, w, h, Frame { rgba: canvas.clone(), dur_ms })?;
        walked += 1;
        match fr.dispose {
            gif::DisposalMethod::Background => {
                for y in 0..fh { let cy = ft + y; if cy >= h as usize { break; } for x in 0..fw { let cx = fl + x; if cx >= w as usize { break; } let t = (cy * w as usize + cx) * 4; canvas[t..t + 4].copy_from_slice(&[0, 0, 0, 0]); } }
            }
            gif::DisposalMethod::Previous => if let Some(b) = before { canvas = b },
            _ => {}
        }
        if !keep_going { break; }
    }
    Ok((w, h, walked))
}

pub(crate) fn for_each_webp(bytes: &[u8], limit: usize, mut f: impl FnMut(usize, u32, u32, Frame) -> Result<bool, AnimError>) -> Result<(u32, u32, usize), AnimError> {
    let dec = Decoder::new(bytes).map_err(|_| aerr(AnimErrorCode::NotAnImage, "That animation could not be read."))?;
    let (w, h) = dec.dimensions();
    if w == 0 || h == 0 { return Err(aerr(AnimErrorCode::NotAnImage, "That picture is empty.")); }
    if w > SOURCE_MAX_SIDE || h > SOURCE_MAX_SIDE { return Err(aerr(AnimErrorCode::ImageTooLarge, format!("That animation is bigger than {SOURCE_MAX_SIDE} px on a side."))); }
    let mut prev_ts = 0i64;
    let mut walked = 0usize;
    for fr in dec.into_iter() {
        if walked >= limit { break; }
        let ts = fr.timestamp() as i64;
        let dur = (ts - prev_ts).max(0) as u64;
        prev_ts = ts;
        let keep_going = f(walked, w, h, Frame { rgba: fr.data().to_vec(), dur_ms: if dur == 0 { 100 } else { dur } })?;
        walked += 1;
        if !keep_going { break; }
    }
    Ok((w, h, walked))
}

// ── the pipeline ──────────────────────────────────────────────────────────────────────────────────

struct Kept { rgba: Vec<u8>, dur_ms: u64 }

/// Keep every k-th frame; the time of the dropped ones goes to the kept frame before them.
fn decimate(kept: &[Kept], k: usize) -> Vec<(&[u8], u64)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < kept.len() {
        let d: u64 = kept[i..(i + k).min(kept.len())].iter().map(|f| f.dur_ms).sum();
        out.push((kept[i].rgba.as_slice(), d));
        i += k;
    }
    out
}

fn encode(frames: &[(Vec<u8>, u64)], w: u32, h: u32, quality: f32) -> Result<Vec<u8>, AnimError> {
    let opts = EncoderOptions {
        anim_params: webp_animation::AnimParams { loop_count: 0 },
        encoding_config: Some(EncodingConfig {
            encoding_type: EncodingType::Lossy(LossyEncodingConfig::default()),
            quality: quality * 100.0,
            method: 3,
        }),
        ..Default::default()
    };
    let mut enc = Encoder::new_with_options((w, h), opts).map_err(|_| aerr(AnimErrorCode::Unsupported, "This phone cannot encode that animation."))?;
    let mut t: i64 = 0;
    for (rgba, dur) in frames {
        check_cancel()?;
        enc.add_frame(rgba, t as i32).map_err(|_| aerr(AnimErrorCode::Unsupported, "This phone cannot encode that animation."))?;
        t += *dur as i64;
    }
    let data = enc.finalize(t as i32).map_err(|_| aerr(AnimErrorCode::Unsupported, "This phone cannot encode that animation."))?;
    Ok(data.to_vec())
}

/// Crop every frame of an animated GIF / WebP to `crop` and store it as an animated WebP of about
/// `out_w x out_h` (already the ANIMATED size: pass `animated_output_size` of the still preset).
pub fn crop_animated(bytes: &[u8], crop: CropFrac, out_w: u32, out_h: u32) -> Result<Cropped, AnimError> {
    // The cancel flag is process-wide (the app runs one crop at a time). Tests run crops in
    // parallel, so they take turns here; otherwise one test's start clears another's cancel.
    #[cfg(test)]
    let _turn = TEST_TURN.lock().unwrap_or_else(|e| e.into_inner());
    CANCEL.store(false, Ordering::Relaxed);
    report(0.0);
    if bytes.len() > INPUT_MAX_BYTES {
        return Err(aerr(AnimErrorCode::InputTooLarge, format!("That file is bigger than {} MB.", INPUT_MAX_BYTES / 1024 / 1024)));
    }
    let kind = sniff(bytes).ok_or_else(|| aerr(AnimErrorCode::NotAnImage, "That file is not an animated GIF or WebP."))?;
    if !is_animated(bytes) { return Err(aerr(AnimErrorCode::NotAnimated, "That picture is not animated.")); }
    if out_w == 0 || out_h == 0 || !(crop.x1 > crop.x0 && crop.y1 > crop.y0) { return Err(aerr(AnimErrorCode::NotAnImage, "That picture is empty.")); }

    // First pass walks frames; we need the count for the keep stride, so it comes from the source
    // (GIF: counted up front, WebP: from the demuxer).
    let total_frames = match kind {
        Kind::Gif => gif_frame_count(bytes, MAX_SOURCE_FRAMES + 1),
        Kind::Webp => webp_frame_count(bytes),
    };
    if total_frames < 2 { return Err(aerr(AnimErrorCode::NotAnimated, "That picture is not animated.")); }
    let limit = total_frames.min(MAX_SOURCE_FRAMES);
    let stride = keep_stride(limit, MAX_OUTPUT_FRAMES);
    let mut trimmed = total_frames > MAX_SOURCE_FRAMES;
    let mut kept: Vec<Kept> = Vec::new();
    let mut total_ms = 0u64;

    let mut on_frame = |i: usize, w: u32, h: u32, fr: Frame| -> Result<bool, AnimError> {
        check_cancel()?;
        if total_ms >= MAX_DURATION_MS { trimmed = true; return Ok(false); }
        let used = fr.dur_ms.max(MIN_FRAME_MS).min(MAX_DURATION_MS - total_ms);
        if used < fr.dur_ms.max(MIN_FRAME_MS) { trimmed = true; }
        total_ms += used;
        if i % stride == 0 {
            let (sx, sy) = (crop.x0.clamp(0.0, 1.0) * w as f64, crop.y0.clamp(0.0, 1.0) * h as f64);
            let (sw, sh) = ((crop.x1.clamp(0.0, 1.0) - crop.x0.clamp(0.0, 1.0)) * w as f64, (crop.y1.clamp(0.0, 1.0) - crop.y0.clamp(0.0, 1.0)) * h as f64);
            kept.push(Kept { rgba: resample(&fr.rgba, w, h, sx, sy, sw.max(1.0), sh.max(1.0), out_w, out_h), dur_ms: used });
        } else if let Some(k) = kept.last_mut() {
            // A frame we skip lends its time to the one kept before it, so playback length is preserved.
            k.dur_ms += used;
        }
        report(0.4 * ((i + 1) as f64 / limit as f64));
        Ok(true)
    };
    match kind {
        Kind::Gif => for_each_gif(bytes, limit, &mut on_frame)?,
        Kind::Webp => for_each_webp(bytes, limit, &mut on_frame)?,
    };
    if kept.is_empty() { return Err(aerr(AnimErrorCode::NotAnImage, "Could not read any frames.")); }

    let mut attempt = 0.0f64;
    for (k, quality, scale) in CROP_RUNGS {
        check_cancel()?;
        let frames = decimate(&kept, k);
        let (w, h) = (((out_w as f32 * scale).round() as u32).max(16), ((out_h as f32 * scale).round() as u32).max(16));
        attempt += 1.0;
        report(0.4 + (0.07 * attempt).min(0.55));
        let scaled: Vec<(Vec<u8>, u64)> = frames.iter().map(|(rgba, d)| {
            if (w, h) == (out_w, out_h) { (rgba.to_vec(), *d) } else { (resample(rgba, out_w, out_h, 0.0, 0.0, out_w as f64, out_h as f64, w, h), *d) }
        }).collect();
        let out = encode(&scaled, w, h, quality)?;
        if out.len() > MAX_OUTPUT_BYTES { continue; }
        report(1.0);
        return Ok(Cropped { bytes: out, frames: scaled.len() as u32, width: w, height: h, duration_ms: scaled.iter().map(|f| f.1).sum(), trimmed });
    }
    Err(aerr(AnimErrorCode::TooComplex, "That animation is too detailed to fit. Try a shorter or simpler one."))
}

/// Frames of an animated GIF / WebP for DISPLAY (ios-chrome-pass B), fully composited by the same decoders the cropper uses
/// (`gif` with disposal honoured, libwebp's WebPAnimDecoder with blend / dispose and sub-frame offsets). iOS used ImageIO's
/// per-index THUMBNAIL of an animated WebP, which is not the composited canvas: the banners every crop produces (lossy
/// animated WebP from libwebp's encoder: small changed rectangles over a kept canvas) came out garbled / off-colour.
#[derive(Debug, Clone)]
pub struct DisplayFrames {
    pub width: u32,
    pub height: u32,
    /// Straight (non-premultiplied) RGBA, `width * height * 4` bytes each, with each frame's display time in ms.
    pub frames: Vec<(Vec<u8>, u64)>,
}

/// The output size and stride for `frame_count` frames of a `w x h` source: at most `max_long` px on the long side, at most
/// `max_frames` frames, and the decoded frames together under `budget_bytes` (side scaled down first, then frames thinned).
/// Pure: unit-tested.
pub fn display_plan(w: u32, h: u32, frame_count: usize, max_long: u32, max_frames: usize, budget_bytes: usize) -> (u32, u32, usize) {
    let stride = keep_stride(frame_count.max(1), max_frames.max(1));
    let kept = frame_count.max(1).div_ceil(stride);
    let long = w.max(h).max(1) as f64;
    let mut k = (max_long.max(1) as f64 / long).min(1.0);
    let per = |k: f64| ((w as f64 * k).round().max(1.0)) * ((h as f64 * k).round().max(1.0)) * 4.0;
    let total = per(k) * kept as f64;
    if total > budget_bytes as f64 { k *= (budget_bytes as f64 / total).sqrt(); }
    // Never below 64 px on the long side (a postage stamp is worse than fewer frames): thin the frames instead.
    let floor = (64.0 / long).min(1.0);
    let mut stride = stride;
    if k < floor {
        k = floor;
        let per_frame = per(k).max(1.0);
        let fit = ((budget_bytes as f64 / per_frame).floor() as usize).max(2);
        stride = stride.max(frame_count.max(1).div_ceil(fit));
    }
    (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1), stride.max(1))
}

/// Decode an animated GIF / WebP for display (see [`DisplayFrames`]). Frames dropped by the stride lend their time to the kept one
/// before them, so the loop keeps its length. `None` for anything that is not an animated GIF / WebP (the caller keeps its still).
pub fn decode_for_display(bytes: &[u8], max_long: u32, max_frames: usize, budget_bytes: usize) -> Option<DisplayFrames> {
    if bytes.len() > INPUT_MAX_BYTES || !is_animated(bytes) { return None; }
    let kind = sniff(bytes)?;
    let total = match kind { Kind::Gif => gif_frame_count(bytes, MAX_SOURCE_FRAMES + 1), Kind::Webp => webp_frame_count(bytes) };
    if total < 2 { return None; }
    let (cw, ch) = canvas_size(bytes, &kind)?;
    let limit = display_frame_limit(cw, ch, total.min(MAX_SOURCE_FRAMES))?;
    let mut plan: Option<(u32, u32, usize)> = None;
    let mut out: Vec<(Vec<u8>, u64)> = Vec::new();
    let mut on_frame = |i: usize, w: u32, h: u32, fr: Frame| -> Result<bool, AnimError> {
        let (ow, oh, stride) = *plan.get_or_insert_with(|| display_plan(w, h, limit, max_long, max_frames, budget_bytes));
        let dur = fr.dur_ms.max(MIN_FRAME_MS);
        if i % stride == 0 {
            let rgba = if (ow, oh) == (w, h) { fr.rgba } else { resample(&fr.rgba, w, h, 0.0, 0.0, w as f64, h as f64, ow, oh) };
            out.push((rgba, dur));
        } else if let Some(last) = out.last_mut() {
            last.1 += dur;
        }
        Ok(true)
    };
    let walked = match kind {
        Kind::Gif => for_each_gif(bytes, limit, &mut on_frame),
        Kind::Webp => for_each_webp(bytes, limit, &mut on_frame),
    };
    walked.ok()?;
    let (width, height, _) = plan?;
    if out.len() < 2 { return None; }
    Some(DisplayFrames { width, height, frames: out })
}

/// Largest canvas (pixels) [`first_frame_png`] will composite: 1 MP = 4 MB of RGBA (the notification extension has ~24 MB in all).
pub const STILL_MAX_CANVAS_PIXELS: u64 = 1_000_000;

/// The FIRST frame of an animated GIF / WebP as a small PNG (at most `max_long` px on the long side, never enlarged), for surfaces that
/// must show a still (notification pictures). `None` for anything that is not an animation, a canvas over [`STILL_MAX_CANVAS_PIXELS`],
/// or bytes that do not decode: the caller keeps whatever it had. Decodes ONE frame, so cost is independent of the loop's length.
pub fn first_frame_png(bytes: &[u8], max_long: u32) -> Option<Vec<u8>> {
    if bytes.len() > INPUT_MAX_BYTES || !is_animated(bytes) { return None; }
    let kind = sniff(bytes)?;
    let (cw, ch) = canvas_size(bytes, &kind)?;
    if cw == 0 || ch == 0 || cw as u64 * ch as u64 > STILL_MAX_CANVAS_PIXELS { return None; }
    let mut first: Option<(u32, u32, Vec<u8>)> = None;
    let mut grab = |_: usize, w: u32, h: u32, fr: Frame| -> Result<bool, AnimError> { first = Some((w, h, fr.rgba)); Ok(false) };
    match kind { Kind::Gif => for_each_gif(bytes, 1, &mut grab), Kind::Webp => for_each_webp(bytes, 1, &mut grab) }.ok()?;
    let (w, h, rgba) = first?;
    if rgba.len() != w as usize * h as usize * 4 { return None; }
    let k = (max_long.max(1) as f64 / w.max(h) as f64).min(1.0);
    let (ow, oh) = (((w as f64 * k).round() as u32).max(1), ((h as f64 * k).round() as u32).max(1));
    let px = if (ow, oh) == (w, h) { rgba } else { resample(&rgba, w, h, 0.0, 0.0, w as f64, h as f64, ow, oh) };
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, ow, oh);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut wr = enc.write_header().ok()?;
        wr.write_image_data(&px).ok()?;
    }
    Some(out)
}

/// The declared canvas of a GIF (logical screen) or WebP (VP8X), read from the header alone.
fn canvas_size(bytes: &[u8], kind: &Kind) -> Option<(u32, u32)> {
    match kind {
        Kind::Gif => (bytes.len() >= 10).then(|| (u16::from_le_bytes([bytes[6], bytes[7]]) as u32, u16::from_le_bytes([bytes[8], bytes[9]]) as u32)),
        Kind::Webp => Decoder::new(bytes).ok().map(|d| d.dimensions()),
    }
}

/// How many of `frames` the display decoder may composite for a `w x h` canvas: `None` = not at all (an empty, over-large or over-wide
/// canvas), else `frames` cut to the work budget (never below 2, so a legal short loop is not thrown away).
pub fn display_frame_limit(w: u32, h: u32, frames: usize) -> Option<usize> {
    if w == 0 || h == 0 || w > SOURCE_MAX_SIDE || h > SOURCE_MAX_SIDE { return None; }
    let px = w as u64 * h as u64;
    if px > DISPLAY_MAX_CANVAS_PIXELS { return None; }
    Some(frames.min(((DISPLAY_WORK_MAX_PIXELS / px) as usize).max(2)))
}

pub(crate) fn webp_frame_count(bytes: &[u8]) -> usize {
    // Demux the container's frame count without decoding pixels: walk RIFF chunks for ANMF.
    let mut o = 12usize;
    let mut n = 0usize;
    while o + 8 <= bytes.len() {
        let size = u32::from_le_bytes([bytes[o + 4], bytes[o + 5], bytes[o + 6], bytes[o + 7]]) as usize;
        if &bytes[o..o + 4] == b"ANMF" { n += 1; }
        o += 8 + size + (size & 1);
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GIF of `n` frames, `w x h`, each a different flat colour, `delay_cs` per frame.
    fn make_gif(w: u16, h: u16, n: usize, delay_cs: u16) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, w, h, &[]).unwrap();
            e.set_repeat(gif::Repeat::Infinite).unwrap();
            for i in 0..n {
                let mut px = vec![0u8; w as usize * h as usize * 3];
                for p in px.chunks_mut(3) { p[0] = (i * 40 % 256) as u8; p[1] = 200; p[2] = (255 - i * 20 % 256) as u8; }
                let mut fr = gif::Frame::from_rgb(w, h, &px);
                fr.delay = delay_cs;
                e.write_frame(&fr).unwrap();
            }
        }
        out
    }

    #[test]
    fn first_frame_png_is_the_first_frame_only_a_small_png() {
        let png_dims = |p: &[u8]| (u32::from_be_bytes(p[16..20].try_into().unwrap()), u32::from_be_bytes(p[20..24].try_into().unwrap()));
        // GIF: frame 0 is (0, 200, 255); a later frame has a different colour, so a wrong frame would show.
        let g = make_gif(320, 160, 6, 5);
        let p = first_frame_png(&g, 256).expect("png");
        assert_eq!(&p[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(png_dims(&p), (256, 128), "long side 256, aspect kept");
        let dec = png::Decoder::new(std::io::Cursor::new(&p));
        let mut r = dec.read_info().unwrap();
        let mut buf = vec![0u8; r.output_buffer_size().unwrap()];
        r.next_frame(&mut buf).unwrap();
        let (red, blue) = (buf[0] as i32, buf[2] as i32);
        assert!(red < 12 && blue > 240, "first frame colour, got r={red} b={blue}");
        // never enlarged
        assert_eq!(png_dims(&first_frame_png(&make_gif(40, 40, 3, 5), 256).unwrap()), (40, 40));
        // WebP animation
        let px = |c: u8| (0..32 * 32).flat_map(|_| [c, 90, 255 - c, 255]).collect::<Vec<u8>>();
        let w = encode(&[(px(10), 100), (px(240), 100), (px(120), 100)], 32, 32, 0.9).unwrap();
        assert!(is_animated(&w));
        assert_eq!(png_dims(&first_frame_png(&w, 256).expect("webp still")), (32, 32));
    }

    #[test]
    fn first_frame_png_refuses_what_is_not_an_animation_or_is_too_big() {
        assert!(first_frame_png(&make_gif(32, 32, 1, 5), 256).is_none(), "one frame: the ordinary picture path");
        assert!(first_frame_png(b"not an image at all", 256).is_none());
        let mut big = make_gif(8, 8, 3, 5);
        big[6..10].copy_from_slice(&[0xB8, 0x0B, 0xB8, 0x0B]); // 3000 x 3000 declared: 9 MP, over the extension-safe cap
        assert!(first_frame_png(&big, 256).is_none());
        let g = make_gif(60, 40, 6, 5);
        let _ = first_frame_png(&g[..g.len() / 2], 256); // truncated: returns, never panics
    }

    #[test]
    fn display_frame_limit_cuts_the_work_and_refuses_a_bomb_canvas() {
        assert_eq!(display_frame_limit(240, 180, 20), Some(20));
        assert_eq!(display_frame_limit(1920, 1080, 600), Some(192));        // 400 M / 2.07 MP
        assert_eq!(display_frame_limit(3840, 2160, 600), Some(48));
        assert_eq!(display_frame_limit(4096, 4096, 600), None);              // 16.7 MP: first frame only, never composited
        assert_eq!(display_frame_limit(4097, 10, 5), None);
        assert_eq!(display_frame_limit(0, 10, 5), None);
        assert_eq!(display_frame_limit(8000, 1, 5), None);                    // wider than the side cap
        assert_eq!(display_frame_limit(4096, 2048, 600), Some(47));
        assert_eq!(display_frame_limit(2896, 2896, 5), Some(5));              // 8.386 MP, 5 frames = 42 M
    }

    #[test]
    fn display_decode_refuses_a_big_canvas_and_a_corrupt_file() {
        // 3000 x 3000 = 9 MP > 8.39 MP: not played (the caller keeps its still).
        let mut big = make_gif(8, 8, 3, 5);
        big[6..10].copy_from_slice(&[0xB8, 0x0B, 0xB8, 0x0B]);               // 3000 x 3000 declared, 8 x 8 frames
        assert!(decode_for_display(&big, 256, 90, 8 << 20).is_none());
        let mut g = make_gif(60, 40, 6, 5);
        let n = g.len();
        for i in (40..n - 2).step_by(5) { g[i] ^= 0x5A; }                     // corrupt the LZW data
        let _ = decode_for_display(&g, 256, 90, 8 << 20);                    // must return (None or a partial loop), never panic or hang
        let _ = decode_for_display(&g[..n / 2], 256, 90, 8 << 20);           // a truncated file too
        // a canvas declared far over the cap with a tiny body
        let mut bomb = make_gif(8, 8, 3, 5);
        bomb[6] = 0xFF; bomb[7] = 0xEA; bomb[8] = 0x60; bomb[9] = 0xEA;       // 60 000 x 60 000
        assert!(decode_for_display(&bomb, 256, 90, 8 << 20).is_none());
    }

    /// gif-freeze evidence run (ignored): `CL_GIF_FIXTURES=<dir of .gif> cargo test -p cl-sync --release display_decode_on_fixtures -- --ignored --nocapture`.
    /// Prints, per file, what the display decoder (iOS's chat path) does: refused, or frames x size, bytes held and time.
    #[test]
    #[ignore]
    fn display_decode_on_fixtures() {
        let Ok(dir) = std::env::var("CL_GIF_FIXTURES") else { return };
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "gif")).collect();
        files.sort();
        for f in files {
            let b = std::fs::read(&f).unwrap();
            let t = std::time::Instant::now();
            let r = decode_for_display(&b, 960, MAX_OUTPUT_FRAMES, 24 << 20);
            let ms = t.elapsed().as_millis();
            match r {
                Some(d) => println!("{:<34} {:>9} B -> {} frames {}x{} = {:.1} MiB in {} ms", f.file_name().unwrap().to_string_lossy(), b.len(), d.frames.len(), d.width, d.height, d.frames.iter().map(|(p, _)| p.len()).sum::<usize>() as f64 / 1048576.0, ms),
                None => println!("{:<34} {:>9} B -> refused / not played ({} ms)", f.file_name().unwrap().to_string_lossy(), b.len(), ms),
            }
        }
    }

    #[test]
    fn display_plan_keeps_small_animations_whole() {
        // 320 x 320, 10 frames, 1024 px cap, 48 MiB: nothing to shrink or thin.
        assert_eq!(display_plan(320, 320, 10, 1024, 90, 48 << 20), (320, 320, 1));
    }

    #[test]
    fn display_plan_caps_the_long_side_and_the_frame_count() {
        let (w, h, stride) = display_plan(800, 320, 100, 400, 50, 1 << 30);
        assert_eq!((w, h), (400, 160));
        assert_eq!(stride, 2);
    }

    #[test]
    fn display_plan_stays_inside_the_byte_budget() {
        // A stored banner (800 x 320, 100 frames) decoded for a 1024 px banner with a 24 MiB budget.
        let budget = 24 << 20;
        let (w, h, stride) = display_plan(800, 320, 100, 1024, 100, budget);
        let kept = 100usize.div_ceil(stride);
        assert!(w as usize * h as usize * 4 * kept <= budget + (w as usize + h as usize) * 4 * kept, "{w}x{h} x{kept}");
        assert!(w < 800 && (w as f64 / h as f64 - 2.5).abs() < 0.05, "aspect kept: {w}x{h}");
    }

    #[test]
    fn display_plan_thins_frames_before_going_below_64_px() {
        let (w, _, stride) = display_plan(256, 256, 600, 256, 600, 64 * 64 * 4 * 10);
        assert_eq!(w, 64);
        assert!(600usize.div_ceil(stride) <= 10, "stride {stride}");
    }

    #[test]
    fn display_frames_are_composited_and_timed() {
        let d = decode_for_display(&make_webp(40, 20, 5, 80), 1024, 90, 48 << 20).expect("animated webp");
        assert_eq!((d.width, d.height, d.frames.len()), (40, 20, 5));
        assert!(d.frames.iter().all(|(px, ms)| px.len() == 40 * 20 * 4 && *ms >= MIN_FRAME_MS));
        let g = decode_for_display(&make_gif(30, 30, 4, 5), 1024, 90, 48 << 20).expect("animated gif");
        assert_eq!(g.frames.len(), 4);
        assert_eq!(g.frames[0].1, 50);
        // Every GIF frame is the full, opaque canvas (composited), in the frame's own colour.
        assert!(g.frames.iter().all(|(px, _)| px.chunks(4).all(|p| p[3] == 255 && p[1] == 200)));
        // Thinned: 5 frames into 2 keeps the whole loop's time.
        let t = decode_for_display(&make_webp(40, 20, 5, 80), 1024, 2, 48 << 20).unwrap();
        assert_eq!(t.frames.len(), 2);
        assert_eq!(t.frames.iter().map(|f| f.1).sum::<u64>(), d.frames.iter().map(|f| f.1).sum::<u64>());
    }

    #[test]
    fn display_frames_rebuild_the_canvas_around_small_changed_rectangles() {
        // libwebp's anim encoder stores only the changed rectangle of each frame (a dot moving over a still background). Each
        // displayed frame must still be the WHOLE picture: background everywhere except the dot.
        let (w, h) = (64u32, 32u32);
        let mut e = Encoder::new((w, h)).unwrap();
        for i in 0..4u32 {
            let px: Vec<u8> = (0..w * h).flat_map(|p| {
                let (x, y) = (p % w, p / w);
                if (x / 8 == i * 2) && y / 8 == 1 { [250u8, 250, 250, 255] } else { [30u8, 90, 160, 255] }
            }).collect();
            e.add_frame(&px, i as i32 * 100).unwrap();
        }
        let bytes = e.finalize(400).unwrap().to_vec();
        let d = decode_for_display(&bytes, 1024, 90, 48 << 20).unwrap();
        assert_eq!(d.frames.len(), 4);
        for (px, _) in &d.frames {
            // The far corners are background in every frame (within lossy error), never transparent or black.
            for &(x, y) in &[(0u32, 0u32), (w - 1, h - 1), (w - 1, 0)] {
                let i = ((y * w + x) * 4) as usize;
                assert_eq!(px[i + 3], 255);
                assert!((px[i] as i32 - 30).abs() < 24 && (px[i + 2] as i32 - 160).abs() < 24, "bg at {x},{y}: {:?}", &px[i..i + 4]);
            }
        }
    }

    #[test]
    fn display_decode_refuses_stills_and_junk() {
        assert!(decode_for_display(&make_gif(10, 10, 1, 5), 256, 90, 1 << 20).is_none());
        assert!(decode_for_display(b"not an image at all", 256, 90, 1 << 20).is_none());
    }

    fn make_webp(w: u32, h: u32, n: usize, delay_ms: i32) -> Vec<u8> {
        let mut e = Encoder::new((w, h)).unwrap();
        for i in 0..n {
            let px: Vec<u8> = (0..w * h).flat_map(|_| [(i * 30 % 256) as u8, 120, 200, 255]).collect();
            e.add_frame(&px, i as i32 * delay_ms).unwrap();
        }
        e.finalize(n as i32 * delay_ms).unwrap().to_vec()
    }

    fn whole() -> CropFrac { CropFrac { x0: 0.0, y0: 0.0, x1: 1.0, y1: 1.0 } }
    fn count_anmf(b: &[u8]) -> usize { webp_frame_count(b) }

    #[test]
    fn sniffing_is_by_bytes() {
        assert_eq!(sniff(&make_gif(8, 8, 2, 5)), Some(Kind::Gif));
        assert_eq!(sniff(&make_webp(8, 8, 2, 50)), Some(Kind::Webp));
        assert_eq!(sniff(b"\x89PNG\r\n\x1a\n...."), None); // APNG is not a candidate on desktop
        assert_eq!(sniff(&[0xFF, 0xD8, 0xFF, 0xE0]), None);
        assert!(is_animated(&make_gif(8, 8, 3, 5)));
        assert!(!is_animated(&make_gif(8, 8, 1, 5)), "a one-frame GIF is a still");
        assert!(is_animated(&make_webp(8, 8, 3, 50)));
        assert!(!is_animated(b"RIFF\x00\x00\x00\x00WEBPVP8 abcdefghijklmnop"), "a still WebP is not animated");
    }

    #[test]
    fn output_size_matches_desktop() {
        assert_eq!(animated_output_size(512, 512), (320, 320));
        assert_eq!(animated_output_size(1200, 480), (800, 320));
        assert_eq!(animated_output_size(100, 100), (100, 100));
    }

    #[test]
    fn stride_caps_output_frames() {
        assert_eq!(keep_stride(60, 100), 1);
        assert_eq!(keep_stride(100, 100), 1);
        assert_eq!(keep_stride(101, 100), 2);
        assert_eq!(keep_stride(600, 100), 6);
    }

    #[test]
    fn gif_stays_animated_with_every_frame() {
        let r = crop_animated(&make_gif(64, 48, 6, 10), whole(), 32, 32).unwrap();
        assert!(webp_has_animation_bit(&r.bytes) && sniff(&r.bytes) == Some(Kind::Webp));
        assert_eq!(r.frames, 6);
        assert_eq!(count_anmf(&r.bytes), 6);
        assert_eq!((r.width, r.height), (32, 32));
        assert!((550..=650).contains(&r.duration_ms), "6 x 100 ms, got {}", r.duration_ms);
        assert!(!r.trimmed);
        // the decoded result is 6 real frames of 32x32
        let n = Decoder::new(&r.bytes).unwrap().into_iter().count();
        assert_eq!(n, 6);
    }

    #[test]
    fn animated_webp_stays_animated() {
        let r = crop_animated(&make_webp(40, 40, 5, 80), whole(), 20, 20).unwrap();
        assert_eq!(r.frames, 5);
        assert!(webp_has_animation_bit(&r.bytes));
        assert!((380..=420).contains(&r.duration_ms), "5 x 80 ms, got {}", r.duration_ms);
    }

    #[test]
    fn crop_rectangle_is_applied() {
        // left half red, right half blue, two frames: cropping the right half yields blue
        let (w, h) = (40u16, 20u16);
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, w, h, &[]).unwrap();
            for _ in 0..2 {
                let mut px = Vec::new();
                for _y in 0..h { for x in 0..w { if x < w / 2 { px.extend_from_slice(&[255, 0, 0]) } else { px.extend_from_slice(&[0, 0, 255]) } } }
                let mut fr = gif::Frame::from_rgb(w, h, &px); fr.delay = 10; e.write_frame(&fr).unwrap();
            }
        }
        let r = crop_animated(&out, CropFrac { x0: 0.5, y0: 0.0, x1: 1.0, y1: 1.0 }, 20, 20).unwrap();
        let f = Decoder::new(&r.bytes).unwrap().into_iter().next().unwrap();
        let d = f.data();
        let mid = (10 * 20 + 10) * 4;
        assert!(d[mid + 2] > 200 && d[mid] < 60, "right half is blue: {:?}", &d[mid..mid + 4]);
    }

    #[test]
    fn longer_than_15_seconds_is_trimmed() {
        // 40 frames x 500 ms = 20 s
        let r = crop_animated(&make_gif(16, 16, 40, 50), whole(), 16, 16).unwrap();
        assert!(r.trimmed);
        assert!(r.duration_ms <= MAX_DURATION_MS, "{}", r.duration_ms);
    }

    #[test]
    fn many_frames_are_thinned_but_keep_their_length() {
        let r = crop_animated(&make_gif(16, 16, 250, 4), whole(), 16, 16).unwrap();
        assert!(r.frames as usize <= MAX_OUTPUT_FRAMES, "{}", r.frames);
        assert!(r.duration_ms >= 9_000 && r.duration_ms <= 11_000, "250 x ~40ms: {}", r.duration_ms);
    }

    #[test]
    fn errors_say_what_desktop_says() {
        assert_eq!(crop_animated(b"not an image at all", whole(), 8, 8).unwrap_err().message, "That file is not an animated GIF or WebP.");
        assert_eq!(crop_animated(&make_gif(8, 8, 1, 5), whole(), 8, 8).unwrap_err().code, AnimErrorCode::NotAnimated);
        let big = vec![0u8; INPUT_MAX_BYTES + 1];
        assert_eq!(crop_animated(&big, whole(), 8, 8).unwrap_err().message, "That file is bigger than 25 MB.");
    }

    #[test]
    fn oversized_canvas_is_refused() {
        // a 5000 x 8 GIF: wider than 4096
        let e = crop_animated(&make_gif(5000, 8, 2, 5), whole(), 16, 16).unwrap_err();
        assert_eq!(e.code, AnimErrorCode::ImageTooLarge);
        assert_eq!(e.message, "That animation is bigger than 4096 px on a side.");
    }

    #[test]
    fn noisy_animation_that_cannot_fit_is_too_complex_or_fits_under_the_cap() {
        // random noise is the worst case for a lossy encoder; whatever happens, the cap holds
        let (w, h) = (800u16, 320u16);
        let mut out = Vec::new();
        {
            let mut e = gif::Encoder::new(&mut out, w, h, &[]).unwrap();
            let mut s = 0x1234_5678u32;
            for _ in 0..40 {
                let mut px = vec![0u8; w as usize * h as usize * 3];
                for p in px.iter_mut() { s ^= s << 13; s ^= s >> 17; s ^= s << 5; *p = s as u8; }
                let mut fr = gif::Frame::from_rgb(w, h, &px); fr.delay = 5; e.write_frame(&fr).unwrap();
            }
        }
        match crop_animated(&out, whole(), 800, 320) {
            Ok(r) => assert!(r.bytes.len() <= MAX_OUTPUT_BYTES),
            Err(e) => assert_eq!(e.code, AnimErrorCode::TooComplex),
        }
    }

    #[test]
    fn cancel_stops_a_crop() {
        // cancel is cleared at the start of a crop, so request it from inside via a pre-set flag
        // after the first call: run once normally (cleared), then verify the flag is honoured by
        // the check used between frames.
        let _turn = TEST_TURN.lock().unwrap_or_else(|e| e.into_inner());
        CANCEL.store(true, Ordering::Relaxed);
        assert_eq!(check_cancel().unwrap_err().code, AnimErrorCode::Cancelled);
        CANCEL.store(false, Ordering::Relaxed);
        assert!(check_cancel().is_ok());
    }

    #[test]
    fn resample_keeps_transparency() {
        let src = vec![255, 0, 0, 255, 0, 255, 0, 0]; // 2x1: opaque red, transparent
        let o = resample(&src, 2, 1, 0.0, 0.0, 2.0, 1.0, 1, 1);
        assert!((126..=129).contains(&o[3]), "half-covered pixel is about half opaque: {}", o[3]);
        assert!(o[0] > 250, "colour is not diluted by the transparent half: {o:?}");
    }
}
