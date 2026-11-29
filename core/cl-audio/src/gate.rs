//! Manual noise gate: a FIXED threshold on the microphone level, chosen by the user. Off by default; the engine has no
//! automatic gate (the noise model and leveller replace it). Below the threshold the output is silent.
//!
//! The detector looks at the mic frame before any processing and the gain is applied to the processed frame, so the
//! chain's own delay acts as look-ahead and word onsets are not clipped.
use crate::FRAME;

/// Close only once the level is this far under the threshold (hysteresis against chatter at the threshold).
const HYST_DB: f32 = 3.0;
/// Stay open this long after the level last exceeded the threshold: word tails and gaps between words.
const HOLD_FRAMES: u32 = 30;
const ATTACK_MS: f32 = 3.0;
const RELEASE_MS: f32 = 80.0;

pub(crate) struct Gate { thr: f32, open: bool, hold: u32, gain: f32, k_up: f32, k_down: f32 }

impl Gate {
    pub fn new(threshold_dbfs: f32) -> Self {
        let k = |ms: f32| 1.0 - (-1.0 / (ms * 0.001 * 48000.0)).exp();
        // starts open: a gate switched on mid-sentence must not swallow the word in progress
        Self { thr: threshold_dbfs.clamp(-100.0, 0.0), open: true, hold: HOLD_FRAMES, gain: 1.0, k_up: k(ATTACK_MS), k_down: k(RELEASE_MS) }
    }
    pub fn set_threshold(&mut self, threshold_dbfs: f32) { self.thr = threshold_dbfs.clamp(-100.0, 0.0); }
    pub fn threshold(&self) -> f32 { self.thr }
    pub fn is_open(&self) -> bool { self.open }
    /// `in_dbfs`: RMS level of this 10 ms mic frame (after the 80 Hz high-pass, before any gain).
    pub fn detect(&mut self, in_dbfs: f32) {
        if in_dbfs >= self.thr { self.open = true; self.hold = HOLD_FRAMES; }
        else if self.open && in_dbfs < self.thr - HYST_DB { if self.hold > 0 { self.hold -= 1; } else { self.open = false; } }
    }
    pub fn apply(&mut self, frame: &mut [f32; FRAME]) {
        let target = if self.open { 1.0 } else { 0.0 };
        if self.gain == target && target == 1.0 { return; }
        let k = if target > self.gain { self.k_up } else { self.k_down };
        for s in frame.iter_mut() { self.gain += (target - self.gain) * k; *s *= self.gain; }
        if (self.gain - target).abs() < 1e-4 { self.gain = target; }
    }
}
