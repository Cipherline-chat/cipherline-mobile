//! Screen-share sound that is added to the outgoing VOICE frame AFTER all voice processing (the mixed fallback of share audio).
//!
//! Why this exists: the old mixed mode put the shared app's sound INTO the microphone buffer (Android
//! `ScreenAudioCapturer` as the mic track's buffer callback, iOS `AudioManager.mixer.capture(appAudio:)`). Both points sit BEFORE
//! libwebrtc's audio processing and before our capture post-processor, so music / game / video sound was noise-suppressed, levelled,
//! gated and (on a quiet moment) muted exactly like a voice. Desktop never does that: it publishes the share sound as its own
//! track with echo cancellation, noise suppression and AGC all off.
//!
//! The phone's mixed mode now captures the share sound on the side, pushes it here ([`ShareMix::push_i16`]), and the capture
//! post-processor (the LAST processing stage, after the engine, the manual gate, the EQ) calls [`ShareMix::mix_s16`] to add it to the
//! frame that is about to be encoded. The share signal therefore never meets NS, AGC, the gate or the mic-volume gain; it is only
//! summed (and hard-limited at int16 full scale, the one non-linear step, only when voice + share would clip).
//!
//! Threading: single producer ([`push_i16`], any one thread at a time: Android's record thread, iOS's receive task) and single
//! consumer ([`mix_s16`], the audio hook thread). Lock-free, no allocation after `new`. The share sound is not played locally, so there is
//! no echo path to worry about.
use std::sync::atomic::{AtomicBool, AtomicI16, AtomicU32, AtomicU64, Ordering};

/// Ring capacity in milliseconds of 48 kHz audio (more than the 250 ms backlog limit).
const CAP_MS: usize = 500;
/// More than this much waiting audio is stale (the consumer stalled, e.g. the mic was muted and the hook idle): the oldest is dropped.
const MAX_BACKLOG_MS: usize = 250;

pub struct ShareMix {
    ring: Box<[AtomicI16]>,
    cap: usize,
    /// total samples ever written / read (monotonic; index = value % cap)
    wr: AtomicU64,
    rd: AtomicU64,
    /// sample rate of what is in the ring (a change clears it)
    src_rate: AtomicU32,
    /// the consumer starts only once this many samples are waiting (absorbs the producer's bursty cadence), and re-primes after an underrun
    prime_ms: u32,
    primed: AtomicBool,
    /// fractional read position in source samples (f32 bits), consumer only
    frac: AtomicU32,
    pushed: AtomicU64,
    dropped_full: AtomicU64,
    mixed_frames: AtomicU64,
    underruns: AtomicU64,
    stale_dropped: AtomicU64,
    clipped: AtomicU64,
}

/// What `stats` reports.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShareMixStats { pub pushed: u64, pub dropped_full: u64, pub mixed_frames: u64, pub underruns: u64, pub stale_dropped: u64, pub clipped: u64 }

impl ShareMix {
    /// `prime_ms`: how much audio must be waiting before mixing starts (0 = mix as soon as a frame's worth is there).
    pub fn new(prime_ms: u32) -> Self {
        let cap = 48 * CAP_MS;
        Self {
            ring: (0..cap).map(|_| AtomicI16::new(0)).collect(), cap,
            wr: AtomicU64::new(0), rd: AtomicU64::new(0), src_rate: AtomicU32::new(0), prime_ms: prime_ms.min(200),
            primed: AtomicBool::new(false), frac: AtomicU32::new(0f32.to_bits()),
            pushed: AtomicU64::new(0), dropped_full: AtomicU64::new(0), mixed_frames: AtomicU64::new(0), underruns: AtomicU64::new(0),
            stale_dropped: AtomicU64::new(0), clipped: AtomicU64::new(0),
        }
    }

    fn backlog(&self) -> usize { (self.wr.load(Ordering::Acquire).saturating_sub(self.rd.load(Ordering::Acquire))) as usize }

    /// Producer: append mono int16 PCM at `rate` Hz (8000..=96000). A rate change clears what was waiting. A full ring drops the NEW samples.
    pub fn push_i16(&self, samples: &[i16], rate: u32) {
        if samples.is_empty() || !(8_000..=96_000).contains(&rate) { return; }
        if self.src_rate.load(Ordering::Relaxed) != rate {
            // only the producer changes the rate; the consumer notices the new value before its next read (it re-checks `src_rate` per call)
            self.rd.store(self.wr.load(Ordering::Acquire), Ordering::Release);
            self.primed.store(false, Ordering::Relaxed);
            self.frac.store(0f32.to_bits(), Ordering::Relaxed);
            self.src_rate.store(rate, Ordering::Release);
        }
        let w = self.wr.load(Ordering::Relaxed);
        let free = self.cap - (w.saturating_sub(self.rd.load(Ordering::Acquire))) as usize;
        let n = samples.len().min(free);
        if n < samples.len() { self.dropped_full.fetch_add((samples.len() - n) as u64, Ordering::Relaxed); }
        for (i, s) in samples[..n].iter().enumerate() { self.ring[((w + i as u64) % self.cap as u64) as usize].store(*s, Ordering::Relaxed); }
        self.wr.store(w + n as u64, Ordering::Release);
        self.pushed.fetch_add(n as u64, Ordering::Relaxed);
    }

    /// Consumer: ADD the next `buf.len()` samples of share sound (resampled to `hook_rate`) to `buf`, a FloatS16 frame (+-32768 full scale; the
    /// hook's own samples are never scaled, filtered or gated), saturating at int16 full scale. Returns true when something was added; on an
    /// underrun (or before priming) `buf` is left exactly as it was.
    pub fn mix_s16(&self, buf: &mut [f32], hook_rate: u32) -> bool {
        let n = buf.len();
        let src = self.src_rate.load(Ordering::Acquire);
        if n == 0 || src == 0 || hook_rate == 0 { return false; }
        // drop stale audio (the hook did not run for a while)
        let max_back = src as usize * MAX_BACKLOG_MS / 1000;
        let mut avail = self.backlog();
        if avail > max_back {
            let keep = (src as usize * self.prime_ms as usize / 1000).max(n * src as usize / hook_rate as usize + 2);
            let skip = avail.saturating_sub(keep);
            self.rd.fetch_add(skip as u64, Ordering::AcqRel);
            self.stale_dropped.fetch_add(skip as u64, Ordering::Relaxed);
            avail -= skip;
        }
        let step = src as f64 / hook_rate as f64;
        let frac = f32::from_bits(self.frac.load(Ordering::Relaxed)) as f64;
        // input samples needed for n outputs: interpolation reads index floor(pos) and floor(pos)+1
        let exact = (step - 1.0).abs() < 1e-12 && frac == 0.0;
        let need = if exact { n } else { ((frac + (n as f64 - 1.0) * step).floor() as usize) + 2 };
        if !self.primed.load(Ordering::Relaxed) {
            let prime = (src as usize * self.prime_ms as usize / 1000).max(need);
            if avail < prime { return false; }
            self.primed.store(true, Ordering::Relaxed);
        }
        if avail < need { self.primed.store(false, Ordering::Relaxed); self.underruns.fetch_add(1, Ordering::Relaxed); return false; }
        let r = self.rd.load(Ordering::Acquire);
        let at = |i: usize| self.ring[((r + i as u64) % self.cap as u64) as usize].load(Ordering::Relaxed) as f32;
        let mut clipped = false;
        if exact {
            for (k, d) in buf.iter_mut().enumerate() { let v = *d + at(k); *d = clip(v, &mut clipped); }
        } else {
            for (k, d) in buf.iter_mut().enumerate() {
                let pos = frac + k as f64 * step;
                let i = pos.floor();
                let t = (pos - i) as f32;
                let (a, b) = (at(i as usize), at(i as usize + 1));
                *d = clip(*d + a + (b - a) * t, &mut clipped);
            }
        }
        if clipped { self.clipped.fetch_add(1, Ordering::Relaxed); }
        let adv = frac + n as f64 * step;
        let used = adv.floor();
        self.frac.store(((adv - used) as f32).to_bits(), Ordering::Relaxed);
        self.rd.fetch_add(used as u64, Ordering::AcqRel);
        self.mixed_frames.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Forget everything waiting (share ended / restarted). Control thread.
    pub fn reset(&self) {
        self.rd.store(self.wr.load(Ordering::Acquire), Ordering::Release);
        self.primed.store(false, Ordering::Relaxed);
        self.frac.store(0f32.to_bits(), Ordering::Relaxed);
    }

    pub fn stats(&self) -> ShareMixStats {
        let g = |a: &AtomicU64| a.load(Ordering::Relaxed);
        ShareMixStats { pushed: g(&self.pushed), dropped_full: g(&self.dropped_full), mixed_frames: g(&self.mixed_frames), underruns: g(&self.underruns), stale_dropped: g(&self.stale_dropped), clipped: g(&self.clipped) }
    }
}

#[inline]
fn clip(v: f32, flag: &mut bool) -> f32 { if v > 32767.0 { *flag = true; 32767.0 } else if v < -32768.0 { *flag = true; -32768.0 } else { v } }

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, rate: f32, hz: f32, amp: f32) -> Vec<i16> { (0..n).map(|i| (amp * (2.0 * std::f32::consts::PI * hz * i as f32 / rate).sin()).round() as i16).collect() }

    #[test]
    fn same_rate_mix_is_an_exact_sum() {
        let m = ShareMix::new(0);
        let s = tone(480, 48_000.0, 440.0, 8000.0);
        m.push_i16(&s, 48_000);
        let mut f: Vec<f32> = (0..480).map(|i| (i as f32 - 240.0) * 3.0).collect();
        let orig = f.clone();
        assert!(m.mix_s16(&mut f, 48_000));
        for i in 0..480 { assert_eq!(f[i], orig[i] + s[i] as f32); }
    }

    #[test]
    fn nothing_waiting_leaves_the_frame_untouched_and_counts_an_underrun_only_after_priming() {
        let m = ShareMix::new(0);
        let mut f = vec![5.0f32; 480];
        assert!(!m.mix_s16(&mut f, 48_000));
        assert!(f.iter().all(|v| *v == 5.0));
        m.push_i16(&tone(480, 48_000.0, 440.0, 1000.0), 48_000);
        assert!(m.mix_s16(&mut f, 48_000));
        let mut g = vec![5.0f32; 480];
        assert!(!m.mix_s16(&mut g, 48_000));
        assert!(g.iter().all(|v| *v == 5.0));
        assert_eq!(m.stats().underruns, 1);
    }

    #[test]
    fn priming_holds_the_mix_back_until_enough_is_waiting() {
        let m = ShareMix::new(40);
        let mut f = vec![0.0f32; 480];
        m.push_i16(&tone(480, 48_000.0, 440.0, 1000.0), 48_000);
        assert!(!m.mix_s16(&mut f, 48_000), "10 ms waiting < 40 ms prime");
        m.push_i16(&tone(1920, 48_000.0, 440.0, 1000.0), 48_000);
        assert!(m.mix_s16(&mut f, 48_000));
    }

    #[test]
    fn saturates_instead_of_wrapping() {
        let m = ShareMix::new(0);
        m.push_i16(&vec![30000i16; 480], 48_000);
        let mut f = vec![30000.0f32; 480];
        assert!(m.mix_s16(&mut f, 48_000));
        assert!(f.iter().all(|v| *v == 32767.0));
        assert_eq!(m.stats().clipped, 1);
    }

    #[test]
    fn a_44k1_source_into_a_48k_hook_keeps_the_tone_level_and_pitch() {
        let m = ShareMix::new(0);
        let src = tone(44_100, 44_100.0, 1000.0, 10_000.0);
        let mut out = Vec::new();
        let mut off = 0;
        // producer delivers 441-sample (10 ms) buffers, the hook takes 480-sample frames
        for _ in 0..90 {
            m.push_i16(&src[off..off + 441], 44_100); off += 441;
            let mut f = vec![0.0f32; 480];
            if m.mix_s16(&mut f, 48_000) { out.extend(f); }
        }
        assert!(out.len() >= 480 * 85, "{}", out.len());
        let body = &out[4800..];
        let rms = (body.iter().map(|v| v * v).sum::<f32>() / body.len() as f32).sqrt();
        assert!((rms - 10_000.0 / 2f32.sqrt()).abs() < 150.0, "rms {rms}");
        let crossings = body.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f32;
        let hz = crossings / (body.len() as f32 / 48_000.0);
        assert!((hz - 1000.0).abs() < 15.0, "hz {hz}");
    }

    #[test]
    fn a_16k_hook_takes_a_48k_source() {
        let m = ShareMix::new(0);
        let src = tone(48_000, 48_000.0, 500.0, 6000.0);
        let mut out = Vec::new();
        for c in 0..90 {
            m.push_i16(&src[c * 480..c * 480 + 480], 48_000);
            let mut f = vec![0.0f32; 160];
            if m.mix_s16(&mut f, 16_000) { out.extend(f); }
        }
        let body = &out[1600..];
        let rms = (body.iter().map(|v| v * v).sum::<f32>() / body.len() as f32).sqrt();
        assert!((rms - 6000.0 / 2f32.sqrt()).abs() < 120.0, "rms {rms}");
    }

    #[test]
    fn stale_audio_is_dropped_not_played_late() {
        let m = ShareMix::new(20);
        m.push_i16(&vec![100i16; 48 * 400], 48_000); // 400 ms backlog > 250 ms
        let mut f = vec![0.0f32; 480];
        assert!(m.mix_s16(&mut f, 48_000));
        assert!(m.stats().stale_dropped > 0);
        assert!(m.backlog() < 48 * 100);
    }

    #[test]
    fn a_full_ring_drops_new_samples_and_counts_them() {
        let m = ShareMix::new(0);
        m.push_i16(&vec![1i16; 48 * 600], 48_000);
        let s = m.stats();
        assert_eq!(s.pushed, 48 * 500);
        assert_eq!(s.dropped_full, 48 * 100);
    }

    #[test]
    fn producer_and_consumer_on_two_threads_lose_nothing_that_fit() {
        use std::sync::Arc;
        let m = Arc::new(ShareMix::new(0));
        let p = m.clone();
        let t = std::thread::spawn(move || { for c in 0..300 { p.push_i16(&vec![(c % 100) as i16 + 1; 480], 48_000); std::thread::sleep(std::time::Duration::from_micros(300)); } });
        let mut total = 0usize;
        let mut zeros = 0usize;
        let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < end && total < 300 * 480 - 480 * 5 {
            let mut f = vec![0.0f32; 480];
            if m.mix_s16(&mut f, 48_000) { total += 480; zeros += f.iter().filter(|v| **v == 0.0).count(); } else { std::thread::sleep(std::time::Duration::from_micros(100)); }
        }
        t.join().unwrap();
        assert!(total >= 300 * 480 - 480 * 10, "{total}");
        assert_eq!(zeros, 0);
    }
}
