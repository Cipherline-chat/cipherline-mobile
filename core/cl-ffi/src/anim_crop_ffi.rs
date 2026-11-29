//! FFI for animated avatar / banner / icon cropping (docs/handoff/settings-media.md). The pixel
//! work is `cl_sync::animated_crop`; these are plain functions (CPU-bound: call them off the UI
//! thread, poll `animated_crop_progress` from another).
use cl_sync::animated_crop as ac;

use super::ClError;

#[derive(uniffi::Record)]
pub struct AnimatedCropFfi {
    /// An animated WebP (`image/webp`).
    pub bytes: Vec<u8>,
    pub frames: u32,
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
    /// The source was longer than 15 s (or had too many frames) and was cut.
    pub trimmed: bool,
}

/// Would this picture MOVE (an animated WebP, or a GIF with at least two frames)? APNG is not a
/// candidate, exactly as on desktop.
#[uniffi::export]
pub fn is_animated_image(bytes: Vec<u8>) -> bool { ac::is_animated(&bytes) }

/// Pixel size an animated crop is stored at for the still preset `out_w x out_h`.
#[uniffi::export]
pub fn animated_crop_size(out_w: u32, out_h: u32) -> Vec<u32> {
    let (w, h) = ac::animated_output_size(out_w, out_h);
    vec![w, h]
}

/// Crop every frame of an animated GIF / WebP to the rectangle `(x0, y0)-(x1, y1)` (fractions of the
/// picture, 0..1) and return an animated WebP of the ANIMATED size for the still preset
/// `out_w x out_h` (512x512 avatar / icon, 1200x480 banner). Errors carry desktop's wording.
#[uniffi::export]
pub fn crop_animated_image(bytes: Vec<u8>, x0: f64, y0: f64, x1: f64, y1: f64, out_w: u32, out_h: u32) -> Result<AnimatedCropFfi, ClError> {
    let (w, h) = ac::animated_output_size(out_w, out_h);
    match ac::crop_animated(&bytes, ac::CropFrac { x0, y0, x1, y1 }, w, h) {
        Ok(r) => Ok(AnimatedCropFfi { bytes: r.bytes, frames: r.frames, width: r.width, height: r.height, duration_ms: r.duration_ms, trimmed: r.trimmed }),
        Err(e) => Err(ClError::Failed { message: if e.code == ac::AnimErrorCode::Cancelled { "Cancelled".into() } else { e.message } }),
    }
}

/// 0.0 ..= 1.0 of the running animated crop.
#[uniffi::export]
pub fn animated_crop_progress() -> f64 { ac::progress() }

/// Stop the running animated crop (it fails with "Cancelled").
#[uniffi::export]
pub fn animated_crop_cancel() { ac::cancel() }

/// One animated picture decoded for display: composited straight-RGBA frames (ios-chrome-pass B).
#[derive(uniffi::Record)]
pub struct AnimationFramesFfi {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes of straight (non-premultiplied) sRGB RGBA per frame.
    pub frames: Vec<Vec<u8>>,
    /// Each frame's display time in ms.
    pub durations_ms: Vec<u64>,
}

/// Decode an animated GIF / WebP for display with the core's compositing decoders: at most `max_long` px on the long side,
/// at most `max_frames` frames, all frames together under `budget_bytes`. None = not an animated GIF / WebP (keep the still).
/// CPU-bound: call it off the UI thread.
#[uniffi::export]
pub fn decode_animation_frames(bytes: Vec<u8>, max_long: u32, max_frames: u32, budget_bytes: u64) -> Option<AnimationFramesFfi> {
    let d = ac::decode_for_display(&bytes, max_long, max_frames as usize, budget_bytes.min(usize::MAX as u64) as usize)?;
    let (frames, durations_ms) = d.frames.into_iter().unzip();
    Some(AnimationFramesFfi { width: d.width, height: d.height, frames, durations_ms })
}
