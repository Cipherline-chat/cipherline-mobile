//! A real frame of a video as a link preview's picture (desktop `src/utils/linkEmbeds/frameGrab.ts`).
//!
//! The PLATFORM decodes (Android `MediaMetadataRetriever`, iOS `AVAssetImageGenerator`), fed ONLY by bytes this core's guarded
//! fetch returned (`cl_sync::embeds_send::grab_read`: the same SSRF-checked, address-pinned, cookie-less, Range-based path the
//! phone's own video player uses, with a byte budget). A decoder is never given a URL. It hands back SMALL frames (at most
//! [`MAX_FRAME_EDGE`] on a side; the core refuses anything bigger, so memory is bounded by us, not by the video), and this module
//! scores them, keeps the best and re-encodes it as a fresh WebP like every other thumbnail.
//!
//! Which moments: ~1 s and 10 % of the way in, then 25 % only when both of those were near-black / flat. Never at 0 (a fade-in's
//! black), never past the end, at least 0.25 s apart (desktop `sampleTimes`).
use crate::thumb::{is_flat, luma_stats, picture_score, reencode_rgba, Encoded, Luma, THUMB_MAX_EDGE};

/// The most bytes of one video a grab may pull (desktop `embed:register-thumb-media`: a 24 MiB budget across its requests).
pub const GRAB_BYTE_BUDGET: u64 = 24 * 1024 * 1024;
/// The most requests one grab may make.
pub const GRAB_MAX_REQUESTS: u32 = 64;
/// The most one read may ask for.
pub const GRAB_READ_MAX: usize = 2 * 1024 * 1024;
/// The overall time a grab may take (desktop FRAME_GRAB_TIMEOUT_MS 9 s; a phone decoder is slower to open a file over the network).
pub const GRAB_TIMEOUT_SECS: u64 = 15;
/// The longest side of a frame the platform may hand back. A frame is at most this x this x 4 bytes.
pub const MAX_FRAME_EDGE: u32 = 960;

/// The moments (seconds) to sample, in order. The third is used only when the first two were poor.
pub fn sample_times(duration_s: Option<f64>) -> Vec<f64> {
    let d = duration_s.filter(|d| d.is_finite() && *d > 0.0);
    let cap = |t: f64| match d { Some(d) => t.min((d - 0.1).max(0.05)), None => t };
    let raw: [f64; 3] = match d { Some(d) => [(d * 0.5).min(1.0), d * 0.1, d * 0.25], None => [1.0, 2.0, 3.0] };
    let mut out: Vec<f64> = Vec::new();
    for t in raw.map(cap) {
        let v = (t.max(0.05) * 1000.0).round() / 1000.0;
        if out.iter().all(|o| (o - v).abs() >= 0.25) { out.push(v); }
    }
    out
}

struct Best { score: f64, at: f64, rgba: Vec<u8>, w: u32, h: u32, luma: Luma }

/// The best frame offered so far.
#[derive(Default)]
pub struct Grabber { best: Option<Best>, samples: u32 }

/// What a finished grab is.
pub struct Grabbed { pub thumb: Encoded, pub video_width: u32, pub video_height: u32, pub duration_s: Option<f64>, pub at_s: f64, pub samples: u32 }

impl Grabber {
    /// One decoded frame (RGBA, `w` x `h`, at most [`MAX_FRAME_EDGE`] a side) of the video at `at` seconds. Returns whether another moment should
    /// be sampled (fewer than two taken, or the best so far is flat). A frame of a wrong size is ignored.
    pub fn offer(&mut self, at: f64, rgba: Vec<u8>, w: u32, h: u32) -> bool {
        let ok = w > 0 && h > 0 && w <= MAX_FRAME_EDGE && h <= MAX_FRAME_EDGE && rgba.len() as u64 == (w as u64) * (h as u64) * 4;
        if ok {
            self.samples += 1;
            if let Some(luma) = luma_stats(&rgba, w, h) {
                let score = picture_score(luma);
                if self.best.as_ref().is_none_or(|b| score > b.score) { self.best = Some(Best { score, at, rgba, w, h, luma }); }
            }
        }
        self.samples < 2 || self.best.as_ref().is_none_or(|b| is_flat(b.luma))
    }

    /// The best frame as a fresh WebP, with the video's own size and length. Err = why not (`flat`: every frame was one colour; `none`: no usable
    /// frame; `size`: an unbelievable video size; `encode`).
    pub fn finish(self, video_width: u32, video_height: u32, duration_s: Option<f64>) -> Result<Grabbed, &'static str> {
        let samples = self.samples;
        let best = self.best.ok_or("none")?;
        if is_flat(best.luma) { return Err("flat"); }
        if video_width == 0 || video_height == 0 || video_width > 16_384 || video_height > 16_384 { return Err("size"); }
        let thumb = reencode_rgba(best.rgba, best.w, best.h, THUMB_MAX_EDGE).ok_or("encode")?;
        let duration_s = duration_s.filter(|d| d.is_finite() && *d > 0.0 && *d <= 86_400.0).map(|d| (d * 100.0).round() / 100.0);
        Ok(Grabbed { thumb, video_width, video_height, duration_s, at_s: best.at, samples })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> Vec<u8> {
        let mut v = Vec::new();
        for y in 0..h { for x in 0..w { let l = f(x, y); v.extend_from_slice(&[l, l, l, 255]); } }
        v
    }
    fn black(w: u32, h: u32) -> Vec<u8> { frame(w, h, |_, _| 2) }
    fn detail(w: u32, h: u32) -> Vec<u8> { frame(w, h, |x, y| (60 + ((x / 4 + y / 4) % 2) * 120) as u8) }

    #[test]
    fn moments_are_one_second_and_ten_and_twenty_five_percent_never_zero_never_past_the_end() {
        assert_eq!(sample_times(Some(60.0)), vec![1.0, 6.0, 15.0]);
        assert_eq!(sample_times(Some(4.0)), vec![1.0, 0.4]);
        // A tiny clip: nothing at 0, nothing at or past the end, at least 0.25 s apart.
        let t = sample_times(Some(0.3));
        assert!(t.iter().all(|x| *x >= 0.05 && *x <= 0.2), "{t:?}");
        for w in t.windows(2) { assert!((w[0] - w[1]).abs() >= 0.25); }
        assert_eq!(sample_times(None), vec![1.0, 2.0, 3.0]);
        assert_eq!(sample_times(Some(f64::NAN)), vec![1.0, 2.0, 3.0]);
        assert_eq!(sample_times(Some(-5.0)), vec![1.0, 2.0, 3.0]);
    }

    #[test]
    fn the_best_frame_wins_and_a_good_pair_ends_the_search() {
        let mut g = Grabber::default();
        assert!(g.offer(1.0, black(32, 18), 32, 18), "one frame taken: ask for another");
        assert!(!g.offer(6.0, detail(32, 18), 32, 18), "two taken and the best has detail: stop");
        let out = g.finish(1920, 1080, Some(60.04)).unwrap();
        assert_eq!((out.video_width, out.video_height, out.duration_s, out.at_s, out.samples), (1920, 1080, Some(60.04), 6.0, 2));
        assert_eq!((out.thumb.mime, out.thumb.flat, out.thumb.designed), ("image/webp", false, false));
    }

    #[test]
    fn a_video_of_only_black_frames_gives_no_picture_and_keeps_asking_until_the_list_ends() {
        let mut g = Grabber::default();
        assert!(g.offer(1.0, black(16, 9), 16, 9));
        assert!(g.offer(6.0, black(16, 9), 16, 9), "two black frames: the third moment is wanted");
        assert!(g.offer(15.0, black(16, 9), 16, 9));
        assert_eq!(g.finish(640, 360, None).err(), Some("flat"));
        assert_eq!(Grabber::default().finish(640, 360, None).err(), Some("none"));
    }

    #[test]
    fn a_frame_larger_than_the_cap_or_of_the_wrong_length_is_ignored_not_decoded() {
        let mut g = Grabber::default();
        g.offer(1.0, vec![0; (MAX_FRAME_EDGE as usize + 1) * 4], MAX_FRAME_EDGE + 1, 1);
        g.offer(1.0, vec![0; 10], 4, 4);
        g.offer(1.0, vec![], 0, 0);
        assert_eq!(g.finish(640, 360, None).err(), Some("none"));
        // Positive control: the same shapes at the cap work.
        let mut g = Grabber::default();
        g.offer(1.0, detail(MAX_FRAME_EDGE, 2), MAX_FRAME_EDGE, 2);
        assert!(g.finish(640, 360, None).is_ok());
    }

    #[test]
    fn an_unbelievable_video_size_or_length_is_refused_or_dropped() {
        let mut g = Grabber::default();
        g.offer(1.0, detail(32, 18), 32, 18);
        assert_eq!(g.finish(0, 360, None).err(), Some("size"));
        let mut g = Grabber::default();
        g.offer(1.0, detail(32, 18), 32, 18);
        assert_eq!(g.finish(100_000, 360, None).err(), Some("size"));
        let mut g = Grabber::default();
        g.offer(1.0, detail(32, 18), 32, 18);
        assert_eq!(g.finish(640, 360, Some(1e12)).unwrap().duration_s, None);
    }
}
