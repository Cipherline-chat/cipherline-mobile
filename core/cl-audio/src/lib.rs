//! # cl-audio
//!
//! Cipherline's call-audio engine. Feed it microphone samples (any sample rate, any block size) and it
//! returns cleaned, level-normalised 48 kHz mono audio:
//!
//! ```text
//! mic -> guard -> 80 Hz high-pass -> noise model -> leveller -> WebRTC AGC2 + limiter + HPF -> out
//! ```
//!
//! The pipeline numbers live in one place, [`profiles`], and mirror the owner-approved offline-rig configs.
//! See the crate README for what every stage does and why.
//!
//! No audio is ever logged or stored. The library never panics on any input.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

// Style lints that would force rewriting the DSP loops (and risk changing float results) are allowed on purpose:
// the code is a bit-exact port of the offline rig.
#![allow(clippy::needless_range_loop, clippy::derivable_impls, clippy::neg_cmp_op_on_partial_ord)]

mod apm;
mod chain;
mod config;
mod engine;
mod error;
#[allow(dead_code)]
mod fastenh;
mod gate;
#[allow(dead_code)]
mod nnlite;
mod ns;
mod ns_fastenh;
pub mod profiles;
mod trim;
mod vad;
mod watchdog;

pub use engine::{Engine, NoiseProfile, Settings, Stats};

/// For this crate's own tests only. Their "voice" is synthetic (a pulse train through formant filters); the speech
/// detector, rightly, does not take it for a person, so the level and continuity tests switch the detector's verdict
/// to "talking". Never called by an app.
#[doc(hidden)]
pub mod testing {
    use std::cell::Cell;
    thread_local! { static ASSUME_SPEECH: Cell<bool> = const { Cell::new(false) }; }
    /// Applies to engines run on the calling thread (each test has its own).
    pub fn assume_speech(on: bool) { ASSUME_SPEECH.with(|c| c.set(on)); }
    pub(crate) fn assumed() -> bool { ASSUME_SPEECH.with(|c| c.get()) }

    /// The shipped auto gain rule, so tests derive their expectations from the config instead of copying its numbers.
    #[derive(Clone, Copy, Debug)]
    pub struct AutoGainRule {
        /// share of a quiet voice's shortfall below the target that is made up (the rest stays quiet)
        pub lift_ratio: f32,
        /// the most a quiet voice is lifted (dB)
        pub max_gain_db: f32,
    }
    pub fn auto_gain_rule() -> AutoGainRule { let t = crate::profiles::light().trim; AutoGainRule { lift_ratio: t.lift_ratio, max_gain_db: t.max_gain_db } }

    /// What the chain did to one 10 ms frame, for `examples/gain_trace.rs`. Frame `i` is the `i`-th frame the chain
    /// processed after [`trace_start`]; its audio is the input of `i * FRAME - delay_samples` onwards.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct FrameTrace {
        /// auto gain actually applied to this frame (dB, make-up gain included; end of the frame's ramp); NaN for a frame the
        /// engine skipped as idle (mic muted: digital silence for over a second)
        pub applied_db: f32,
        /// auto gain the talker's level calls for (dB); what `Engine::device_gain_db` reports
        pub learned_db: f32,
        /// the speech detector's verdict for this frame (with its hold), as the chain used it
        pub talking: bool,
        /// the speech detector's latest probability
        pub prob: f32,
        /// compressor gain (dB, 0 or negative)
        pub comp_db: f32,
        /// pause-mute gain, linear 0..1
        pub pause: f32,
        /// the voice level the auto gain is following (dBFS at the mic); NaN until speech was heard
        pub level_dbfs: f32,
        /// the noise floor the model leaves in the non-speech frames (dBFS at the mic); NaN until one was seen
        pub floor_dbfs: f32,
        /// the most gain that floor allows (dB, make-up gain at least); infinite until a floor was seen
        pub cap_db: f32,
        /// the noise model's own speech probability for this frame (the one the auto gain learns on)
        pub side_prob: f32,
    }
    thread_local! { static TRACE: std::cell::RefCell<Option<Vec<FrameTrace>>> = const { std::cell::RefCell::new(None) }; }
    /// Start recording one [`FrameTrace`] per frame for engines run on the calling thread (clears any earlier trace).
    pub fn trace_start() { TRACE.with(|t| *t.borrow_mut() = Some(Vec::new())); }
    /// Stop recording and return what was recorded.
    pub fn trace_take() -> Vec<FrameTrace> { TRACE.with(|t| t.borrow_mut().take().unwrap_or_default()) }
    pub(crate) fn tracing() -> bool { TRACE.with(|t| t.borrow().is_some()) }
    pub(crate) fn trace_push(f: FrameTrace) { TRACE.with(|t| if let Some(v) = t.borrow_mut().as_mut() { v.push(f); }); }

    /// The Strong noise stage on its own (FastEnhancer B+S, band merge), 48 kHz in and out in frames of `FRAME`, for the
    /// delay and offline-comparison tools and tests. Not used by the engine (it builds the stage itself).
    pub struct FastEnhStage { st: crate::ns_fastenh::FastEnh }
    impl FastEnhStage {
        pub fn new() -> Option<Self> { crate::ns_fastenh::FastEnh::new(&crate::config::Ns::default()).ok().map(|st| Self { st }) }
        /// Total delay in 48 kHz samples.
        pub fn delay_samples(&self) -> usize { use crate::ns::NsStage; self.st.delay_samples() }
        /// Process one frame in place (the output lags the input by `delay_samples`).
        pub fn process(&mut self, frame: &mut [f32; crate::FRAME]) { use crate::ns::NsStage; self.st.process(frame) }
        /// The input delayed by `delay_samples`, as the stage reports it for the frame just processed.
        pub fn dry(&self) -> &[f32; crate::FRAME] { use crate::ns::NsStage; self.st.dry() }
        /// Frames in which the output FIFO ran dry (always 0).
        pub fn underruns(&self) -> u32 { self.st.underruns }
        pub fn reset(&mut self) { use crate::ns::NsStage; self.st.reset() }
    }

    /// A FastEnhancer (model S if `small`, else B) fed a synthetic signal, for `examples/fastenh_bench.rs`,
    /// `tests/no_alloc.rs` and a wasm timing export. Not used by the engine.
    pub struct FastEnhProbe { m: crate::fastenh::FastEnhancer, hop: usize }
    impl FastEnhProbe {
        pub fn new(small: bool) -> Option<Self> {
            let m = if small { crate::fastenh::FastEnhancer::model_s() } else { crate::fastenh::FastEnhancer::model_b() };
            m.ok().map(|m| Self { m, hop: 0 })
        }
        /// One caller-supplied hop of 16 kHz audio through the model (for comparing against another runtime).
        pub fn process(&mut self, input: &[f32; 256], output: &mut [f32; 256]) { self.m.process_hop(input, output) }
        /// Process the next hop; returns its first output sample (so the work cannot be optimised away).
        pub fn hop(&mut self) -> f32 {
            let mut input = [0f32; 256];
            for (i, v) in input.iter_mut().enumerate() {
                *v = 0.1 * (((self.hop * 256 + i) as f32) * 0.05).sin() + 0.01 * ((i * 7919 + self.hop * 31) % 17) as f32;
            }
            self.hop += 1;
            let mut out = [0f32; 256];
            self.m.process_hop(&input, &mut out);
            out[0]
        }
    }
}
pub use error::Error;

/// Samples per processing frame (10 ms at 48 kHz). The engine's internal block size.
pub const FRAME: usize = 480;
/// Output sample rate in Hz.
pub const OUTPUT_RATE: u32 = 48_000;

pub(crate) fn rms_dbfs(x: &[f32]) -> f32 {
    let p: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len().max(1) as f64;
    (10.0 * (p + 1e-12).log10()) as f32
}

#[cfg(all(feature = "dfn-core", target_arch = "wasm32", target_os = "unknown"))]
mod wasm_rng {
    // Hash-map seeds only; nothing secret is ever derived from this.
    fn fill(buf: &mut [u8]) -> Result<(), getrandom::Error> { for (i, b) in buf.iter_mut().enumerate() { *b = (i as u8).wrapping_mul(151).wrapping_add(43); } Ok(()) }
    getrandom::register_custom_getrandom!(fill);
}
