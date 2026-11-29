//! "FastEnh": the noise stage of the in-page Strong profile. Two 16 kHz speech enhancers, FastEnhancer-B and
//! FastEnhancer-S (`fastenh.rs`), average their outputs; everything above the models' band is kept from the microphone
//! and scaled by how much the models removed below it.
//!
//! ```text
//!                      +-> decimate /3 (FIR 61) -> hop buffer 256 -> model B + model S, averaged -> FIFO -> upsample x3 (FIR 61) --> lo -+
//!   mic (48 kHz) -+----+                                                                                                                (+) -> out
//!                      +-> xl = low-pass 7.5 kHz (FIR 193), hi = mic - xl (aligned)  x  per-frame gain from energy(lo)/energy(xl) --------+
//! ```
//!
//! ## Two filters, two jobs
//! * **The models' own resampler** (`Fir::resampler`): Kaiser (beta 5) windowed sinc, 61 taps, -6 dB at 8 kHz. This is
//!   what scipy's `resample_poly(x, 1, 3)` uses, and it matters: it passes 7 kHz to within 0.3 dB and 7.5 kHz to within
//!   2 dB. The models were trained on full-band 16 kHz audio and judge a crunch or a thump by its top octave; a first
//!   version of this stage fed them the band-split filter below instead (-6 dB at 7.5 kHz, 65 dB down by 8 kHz), and on
//!   the loud-eating reference take that made the models take 12 to 28 dB more of the loud non-speech away than they do
//!   when given a normal 16 kHz signal (Discord keeps such sounds), which cost about 1 point of the take-2 score (2026-11-22;
//!   the test `the_models_resampler_keeps_the_top_octave_of_their_band` is the synthetic version of the check). Aliasing of what lies above 8 kHz is at -50 dB or lower
//!   (above 9.2 kHz) - the same as with scipy's.
//! * **The band split** (`Fir::split`): one Kaiser-windowed sinc, 193 taps (beta 6.2), cut-off (-6 dB) 7.5 kHz,
//!   transition 7.0-8.0 kHz, 65 dB stop band from 8 kHz up (Kaiser formula N = (A-7.95)/(2.285 dw)), flat to a fraction
//!   of a dB below 7 kHz (both asserted in the tests). It is run at the full rate on the microphone: `xl` is the
//!   microphone's own low band, `hi = mic - xl` the complement, so the split loses nothing, and `xl`'s energy is what the
//!   models' output is compared with.
//! Both are linear phase: delays of 30 samples at 48 kHz (the resampler, each way) and 96 (the split).
//!
//! ## Why the delay is what it is
//! A hop is 256 samples at 16 kHz, a frame 160, so hops complete after 5 of every 8 frames, never two in a frame.
//! Running both models on the frame that completes a hop would cost about 3 ms of CPU in that frame and ~0 in the
//! rest. Spreading the work (see `Sched`) lets a frame hold at most `JOB_BUDGET` units of work (B = 1, S = 2), so no
//! frame runs more than one S or two B: the worst frame is about one S, not B + S. The price is that a hop's average
//! is ready later, so the output FIFO is pre-filled with `d` samples of silence: `d` is the smallest number for
//! which the FIFO can never run dry, found by running the same scheduler on counters at construction (`needed_prefill`).
//! Total delay at 48 kHz = 2 x 30 (resampler) + 3 x (model lag + d) + 480 (the gain looks one frame ahead); `d` is
//! raised from that minimum (544 samples, total 2940) to keep the stage's historical 3072 (`DELAY_FLOOR_48K`).
//!
//! No heap allocation after `new`; no panics (every index is bounded by construction).
use crate::config::Ns;
use crate::fastenh::{FastEnhancer, HOP};
use crate::ns::{NsStage, Vad};
use crate::FRAME;

/// Band split: taps, Kaiser beta, cut-off.
const NT: usize = 193;
const D48: usize = (NT - 1) / 2; // 96
const KAISER_BETA: f64 = 6.2;
const CUTOFF_HZ: f64 = 7500.0;
/// The models' resampler: taps (= 2 * 10 * 3 + 1, as scipy's resample_poly(x, 1, 3)), Kaiser beta, cut-off (-6 dB).
const NR: usize = 61;
const DR: usize = (NR - 1) / 2; // 30 at 48 kHz = 10 at 16 kHz
const RES_BETA: f64 = 5.0;
const RES_CUTOFF_HZ: f64 = 8000.0;
const PH: usize = NR.div_ceil(3); // taps per polyphase branch of the interpolator (21)
/// Samples of 16 kHz audio per 10 ms frame.
const F16: usize = FRAME / 3;
/// Both models: the output lags the input by this many 16 kHz samples (measured by cross-correlation, see the tests).
pub(crate) const MODEL_LAG_16K: usize = 256;
/// Hops that may wait for a model at once (ring size); the tests assert the scheduler never needs more than half.
const Q: usize = 16;
/// Work units a frame may spend on models (B costs 1, S costs 2: their measured cost ratio is close to that).
const JOB_BUDGET: u32 = 2;
const COST_B: u32 = 1;
const COST_S: u32 = 2;
/// The delay this stage has always reported (48 kHz samples), kept as a floor: the models' resampler is 132 samples
/// shorter than the band-split filter the first version fed them, and the engine's delay (what callers read from
/// `delay_samples`, and what offline comparisons are aligned by) stays at the number it had. The FIFO simply starts a
/// little fuller (44 samples at 16 kHz = 2.75 ms); it costs no CPU.
const DELAY_FLOOR_48K: usize = 3072;
/// FIFO of averaged 16 kHz samples (power of two, comfortably above prefill + one hop).
const FIFO: usize = 4096;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, q) = (1.0f64, 1.0f64, x * x / 4.0);
    for k in 1..60 { term *= q / (k * k) as f64; sum += term; if term < 1e-18 * sum { break; } }
    sum
}

/// A Kaiser-windowed sinc low-pass with unity gain at DC (`nt` taps, odd), plus the polyphase branches of the
/// interpolator (coefficients reversed, scaled by 3 to make up for the zero stuffing; `ph` taps each).
struct Fir { h: Vec<f32>, rph: [Vec<f32>; 3] }
impl Fir {
    fn design(nt: usize, beta: f64, cutoff_hz: f64, ph: usize) -> Self {
        let fc = cutoff_hz / 48000.0;
        let m = (nt - 1) as f64 / 2.0;
        let i0b = bessel_i0(beta);
        let mut hd = vec![0f64; nt];
        let mut sum = 0.0f64;
        for (i, v) in hd.iter_mut().enumerate() {
            let x = i as f64 - m;
            let sinc = if x.abs() < 1e-9 { 2.0 * fc } else { (2.0 * std::f64::consts::PI * fc * x).sin() / (std::f64::consts::PI * x) };
            let r = x / m;
            let w = bessel_i0(beta * (1.0 - r * r).max(0.0).sqrt()) / i0b;
            *v = sinc * w; sum += *v;
        }
        let h: Vec<f32> = hd.iter().map(|s| (*s / sum) as f32).collect();
        let mut rph = [vec![0f32; ph], vec![0f32; ph], vec![0f32; ph]];
        for (p, row) in rph.iter_mut().enumerate() {
            for (r, c) in row.iter_mut().enumerate() {
                let j = 3 * (ph - 1 - r) + p;
                if j < nt { *c = 3.0 * h[j]; }
            }
        }
        Self { h, rph }
    }
    /// The filter around the models: what they are given and what is made of what they return.
    fn resampler() -> Self { Self::design(NR, RES_BETA, RES_CUTOFF_HZ, PH) }
    /// The band split at 7.5 kHz.
    fn split() -> Self { Self::design(NT, KAISER_BETA, CUTOFF_HZ, 1) }
}

/// Dot product with 8 independent accumulators (so the compiler can vectorise it without reordering float adds).
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
    let (ra, rb) = (ca.remainder(), cb.remainder());
    for (x, y) in ca.zip(cb) { for l in 0..8 { acc[l] += x[l] * y[l]; } }
    let mut s = (acc[0] + acc[4]) + (acc[1] + acc[5]) + ((acc[2] + acc[6]) + (acc[3] + acc[7]));
    for (x, y) in ra.iter().zip(rb) { s += x * y; }
    s
}

/// 48 kHz -> 16 kHz. Output sample m is the microphone at 48 kHz sample 3m - 30.
struct Dec { buf: Vec<f32> }
impl Dec {
    fn new() -> Self { Self { buf: vec![0.0; NR - 1 + FRAME] } }
    fn run(&mut self, fir: &Fir, x: &[f32; FRAME], out: &mut [f32; F16]) {
        self.buf.copy_within(FRAME.., 0);
        self.buf[NR - 1..].copy_from_slice(x);
        for (m, o) in out.iter_mut().enumerate() { *o = dot(&fir.h, &self.buf[3 * m..3 * m + NR]); }
    }
}

/// 16 kHz -> 48 kHz (zero stuffing + the same filter, polyphase). Input sample m appears at output 3m + 30.
struct Up { buf: Vec<f32> }
impl Up {
    fn new() -> Self { Self { buf: vec![0.0; PH - 1 + F16] } }
    fn run(&mut self, fir: &Fir, u: &[f32; F16], out: &mut [f32; FRAME]) {
        self.buf.copy_within(F16.., 0);
        self.buf[PH - 1..].copy_from_slice(u);
        for m in 0..F16 {
            let w = &self.buf[m..m + PH];
            for p in 0..3 { out[3 * m + p] = dot(&fir.rph[p], w); }
        }
    }
}

/// The band split's low-pass at the full rate: output sample i is the low band of the microphone at i - 96.
struct Split { buf: Vec<f32> }
impl Split {
    fn new() -> Self { Self { buf: vec![0.0; NT - 1 + FRAME] } }
    fn run(&mut self, fir: &Fir, x: &[f32; FRAME], out: &mut [f32; FRAME]) {
        self.buf.copy_within(FRAME.., 0);
        self.buf[NT - 1..].copy_from_slice(x);
        for (i, o) in out.iter_mut().enumerate() { *o = dot(&fir.h, &self.buf[i..i + NT]); }
    }
}

/// Fixed delay line, any length (0 = pass through).
struct Delay { buf: Vec<f32>, pos: usize }
impl Delay {
    fn new(n: usize) -> Self { Self { buf: vec![0.0; n], pos: 0 } }
    fn run(&mut self, x: &[f32; FRAME], out: &mut [f32; FRAME]) {
        let n = self.buf.len();
        if n == 0 { *out = *x; return; }
        for i in 0..FRAME { out[i] = self.buf[self.pos]; self.buf[self.pos] = x[i]; self.pos += 1; if self.pos == n { self.pos = 0; } }
    }
    fn reset(&mut self) { self.buf.fill(0.0); self.pos = 0; }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Job { B(u32), S(u32) }
/// Which model runs on which hop in which frame. Counters only (no audio), so `needed_prefill` can run it ahead of time.
/// Oldest hop first, B before S; a job runs if it fits in what is left of the frame's budget (the first job of a frame
/// always runs).
#[derive(Clone, Copy, Default)]
struct Sched { n_in: u32, b_next: u32, s_next: u32, comb: u32 }
impl Sched {
    fn next_job(&mut self, spent: u32) -> Option<Job> {
        let b = (self.b_next < self.n_in).then_some(self.b_next);
        let s = (self.s_next < self.n_in).then_some(self.s_next);
        let order: [Option<Job>; 2] = match (b, s) {
            (Some(hb), Some(hs)) if hs < hb => [Some(Job::S(hs)), Some(Job::B(hb))],
            (hb, hs) => [hb.map(Job::B), hs.map(Job::S)],
        };
        for j in order.into_iter().flatten() {
            let c = match j { Job::B(_) => COST_B, Job::S(_) => COST_S };
            if spent == 0 || spent + c <= JOB_BUDGET {
                match j { Job::B(_) => self.b_next += 1, Job::S(_) => self.s_next += 1 }
                return Some(j);
            }
        }
        None
    }
    /// The next hop whose B and S outputs are both done.
    fn next_combined(&mut self) -> Option<u32> {
        if self.comb < self.b_next.min(self.s_next) { self.comb += 1; Some(self.comb - 1) } else { None }
    }
}

/// (samples of silence the output FIFO must start with so it never runs dry, most hops ever waiting)
fn needed_prefill() -> (usize, u32) {
    let (mut s, mut need, mut pending) = (Sched::default(), 0usize, 0u32);
    for k in 0..4000usize {
        s.n_in += ((160 * (k + 1)) / HOP - (160 * k) / HOP) as u32;
        let mut spent = 0;
        while let Some(j) = s.next_job(spent) { spent += match j { Job::B(_) => COST_B, Job::S(_) => COST_S }; }
        while s.next_combined().is_some() {}
        need = need.max((160 * (k + 1)).saturating_sub(HOP * s.comb as usize));
        pending = pending.max(s.n_in - s.comb);
    }
    (need, pending)
}

pub(crate) struct FastEnh {
    mix: f32,
    res: Fir, spl: Fir,
    dec: Dec, up_lo: Up, split: Split,
    b: FastEnhancer, s: FastEnhancer,
    sched: Sched,
    fill: usize,
    inq: Vec<f32>, ob: Vec<f32>, os: Vec<f32>,
    fifo: Vec<f32>, f_rd: usize, f_len: usize,
    prefill: usize,
    /// microphone delayed by 96 (what `hi` is formed against), and the lines that bring `hi` and `xl` level with `lo`
    x96: Delay, hi_dl: Delay, xl_dl: Delay, dry_dl: Delay,
    delay: usize,
    prev_lo: [f32; FRAME], prev_hi: [f32; FRAME], prev_g: f32, ramp_from: f32,
    wet: [f32; FRAME], dry_al: [f32; FRAME],
    vad_st: Vad, vad: f32,
    /// frames where the FIFO ran dry (must stay 0; asserted in the tests)
    pub underruns: u32,
}

impl FastEnh {
    pub fn new(cfg: &Ns) -> Result<Self, String> {
        let (needed, pending) = needed_prefill();
        if pending as usize + 2 > Q { return Err("fastenh: scheduler backlog exceeds its ring".into()); }
        // total = 2 * DR + 3 * (MODEL_LAG_16K + prefill) + FRAME, never below DELAY_FLOOR_48K (which this makes exact)
        let floor_prefill = (DELAY_FLOOR_48K.saturating_sub(2 * DR + FRAME)).div_ceil(3).saturating_sub(MODEL_LAG_16K);
        let prefill = needed.max(floor_prefill);
        let model = 3 * (MODEL_LAG_16K + prefill);
        let lo_delay = 2 * DR + model; // microphone -> `lo`
        let delay = lo_delay + FRAME;
        let mut me = Self {
            mix: cfg.mix.clamp(0.0, 1.0), res: Fir::resampler(), spl: Fir::split(), dec: Dec::new(), up_lo: Up::new(), split: Split::new(),
            b: FastEnhancer::model_b()?, s: FastEnhancer::model_s()?,
            sched: Sched::default(), fill: 0,
            inq: vec![0.0; Q * HOP], ob: vec![0.0; Q * HOP], os: vec![0.0; Q * HOP],
            fifo: vec![0.0; FIFO], f_rd: 0, f_len: 0, prefill,
            x96: Delay::new(D48), hi_dl: Delay::new(lo_delay - D48), xl_dl: Delay::new(lo_delay - D48), dry_dl: Delay::new(delay),
            delay, prev_lo: [0.0; FRAME], prev_hi: [0.0; FRAME], prev_g: 0.0, ramp_from: 0.0,
            wet: [0.0; FRAME], dry_al: [0.0; FRAME], vad_st: Vad::new(), vad: 0.0, underruns: 0,
        };
        me.f_len = prefill;
        Ok(me)
    }

    fn fifo_push(&mut self, x: &[f32]) {
        for &v in x { let w = (self.f_rd + self.f_len) % FIFO; self.fifo[w] = v; self.f_len += 1; }
    }
}

fn energy(x: &[f32]) -> f64 { x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len() as f64 }

impl NsStage for FastEnh {
    fn process(&mut self, frame: &mut [f32; FRAME]) {
        let x = *frame;
        // ---- low band: decimate, hop buffer, models
        let mut y16 = [0f32; F16];
        self.dec.run(&self.res, &x, &mut y16);
        for &v in y16.iter() {
            let slot = (self.sched.n_in as usize % Q) * HOP;
            self.inq[slot + self.fill] = v;
            self.fill += 1;
            if self.fill == HOP { self.fill = 0; self.sched.n_in += 1; }
        }
        let mut spent = 0;
        let (mut tin, mut tout) = ([0f32; HOP], [0f32; HOP]);
        while let Some(j) = self.sched.next_job(spent) {
            let (h, small) = match j { Job::B(h) => (h as usize % Q, false), Job::S(h) => (h as usize % Q, true) };
            tin.copy_from_slice(&self.inq[h * HOP..(h + 1) * HOP]);
            if small { self.s.process_hop(&tin, &mut tout); self.os[h * HOP..(h + 1) * HOP].copy_from_slice(&tout); spent += COST_S; }
            else { self.b.process_hop(&tin, &mut tout); self.ob[h * HOP..(h + 1) * HOP].copy_from_slice(&tout); spent += COST_B; }
        }
        while let Some(h) = self.sched.next_combined() {
            let h = h as usize % Q;
            for i in 0..HOP { tout[i] = 0.5 * (self.ob[h * HOP + i] + self.os[h * HOP + i]); }
            self.fifo_push(&tout);
        }
        let mut u16 = [0f32; F16];
        for v in u16.iter_mut() {
            if self.f_len == 0 { self.underruns += 1; continue; }
            *v = self.fifo[self.f_rd]; self.f_rd = (self.f_rd + 1) % FIFO; self.f_len -= 1;
        }
        let mut lo = [0f32; FRAME];
        self.up_lo.run(&self.res, &u16, &mut lo);
        // ---- the microphone's own low band and the high band left over, both delayed to line up with `lo`
        let mut xl = [0f32; FRAME];
        self.split.run(&self.spl, &x, &mut xl);
        let mut x96 = [0f32; FRAME];
        self.x96.run(&x, &mut x96);
        let mut hi = [0f32; FRAME];
        for i in 0..FRAME { hi[i] = x96[i] - xl[i]; }
        let (mut hi_al, mut xl_al) = ([0f32; FRAME], [0f32; FRAME]);
        self.hi_dl.run(&hi, &mut hi_al);
        self.xl_dl.run(&xl, &mut xl_al);
        // ---- gain of the high band for this frame: how much of the low band's energy the models left
        let g = ((energy(&lo) + 1e-14) / (energy(&xl_al) + 1e-12)).clamp(0.0, 1.0).sqrt() as f32;
        // the previous frame's output can now be finished: its gain is the smaller of its own and this frame's
        let g_prev = self.prev_g.min(g);
        for i in 0..FRAME {
            let t = (i + 1) as f32 / FRAME as f32;
            let gi = self.ramp_from + (g_prev - self.ramp_from) * t;
            self.wet[i] = self.prev_lo[i] + self.prev_hi[i] * gi;
        }
        self.ramp_from = g_prev;
        self.prev_lo = lo; self.prev_hi = hi_al; self.prev_g = g;
        // ---- time-aligned dry and the speech probability of the dry frame
        self.dry_dl.run(&x, &mut self.dry_al);
        self.vad = self.vad_st.prob(&self.dry_al);
        for i in 0..FRAME { frame[i] = self.mix * self.wet[i] + (1.0 - self.mix) * self.dry_al[i]; }
    }
    fn delay_samples(&self) -> usize { self.delay }
    fn side(&self) -> (&[f32; FRAME], f32) { (&self.wet, self.vad) }
    fn dry(&self) -> &[f32; FRAME] { &self.dry_al }
    fn dry_vad(&self) -> f32 { self.vad }
    fn reset(&mut self) {
        self.b.reset(); self.s.reset();
        self.dec = Dec::new(); self.up_lo = Up::new(); self.split = Split::new();
        self.sched = Sched::default(); self.fill = 0;
        self.inq.fill(0.0); self.ob.fill(0.0); self.os.fill(0.0); self.fifo.fill(0.0);
        self.f_rd = 0; self.f_len = self.prefill;
        self.x96.reset(); self.hi_dl.reset(); self.xl_dl.reset(); self.dry_dl.reset();
        self.prev_lo = [0.0; FRAME]; self.prev_hi = [0.0; FRAME]; self.prev_g = 0.0; self.ramp_from = 0.0;
        self.wet = [0.0; FRAME]; self.dry_al = [0.0; FRAME];
        self.vad_st = Vad::new(); self.vad = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A voice-like test signal at 48 kHz: a wandering 95-170 Hz pitch (so it never correlates with itself at a different lag), 40 harmonics with a falling spectrum, 4 Hz syllables, a little hiss.
    fn voice(n: usize) -> Vec<f32> {
        let tau = std::f64::consts::TAU;
        let (mut ph, mut s) = (0.0f64, 7u32);
        (0..n).map(|i| {
            let t = i as f64 / 48000.0;
            ph += (125.0 + 30.0 * (tau * 0.37 * t).sin() + 15.0 * (tau * 1.3 * t).sin()) / 48000.0;
            let mut v = 0.0;
            for h in 1..=40u32 { let f = h as f64 * 125.0; if f < 8000.0 { v += (tau * ph * h as f64).sin() / (h as f64).powf(1.2) * (1.0 + (-((f - 700.0) / 500.0).powi(2)).exp() * 3.0); } }
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let hiss = ((s >> 8) as f64 / 16777216.0 - 0.5) * 0.002;
            (0.04 * v * (0.55 + 0.45 * (tau * 4.0 * t).sin()) + hiss) as f32
        }).collect()
    }

    fn stage() -> FastEnh { FastEnh::new(&crate::config::Ns::default()).unwrap() }
    fn run_stage(st: &mut FastEnh, x: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(x.len());
        for c in x.chunks_exact(FRAME) { let mut f = [0f32; FRAME]; f.copy_from_slice(c); st.process(&mut f); out.extend_from_slice(&f); }
        out
    }
    /// best lag in `lo..=hi` at which y[n + lag] lines up with x[n] (cross-correlation), and the normalised peak
    fn xcorr_lag(x: &[f32], y: &[f32], lo: usize, hi: usize) -> (usize, f64) {
        let n = x.len().min(y.len()) - hi - 1;
        let ex: f64 = x[..n].iter().map(|&v| (v as f64).powi(2)).sum();
        let (mut best, mut bl) = (f64::MIN, lo);
        for lag in lo..=hi {
            let c: f64 = x[..n].iter().zip(&y[lag..lag + n]).map(|(&a, &b)| a as f64 * b as f64).sum();
            if c > best { best = c; bl = lag; }
        }
        let ey: f64 = y[bl..bl + n].iter().map(|&v| (v as f64).powi(2)).sum();
        (bl, best / (ex * ey).sqrt().max(1e-30))
    }

    fn response(h: &[f32], hz: f64) -> f64 {
        let w = std::f64::consts::TAU * hz / 48000.0;
        let (mut re, mut im) = (0.0f64, 0.0f64);
        for (j, &c) in h.iter().enumerate() { re += c as f64 * (w * j as f64).cos(); im -= c as f64 * (w * j as f64).sin(); }
        (re * re + im * im).sqrt()
    }

    #[test]
    fn band_split_filter_has_unity_dc_a_flat_pass_band_and_65_db_stop_band() {
        let f = Fir::split();
        let resp = |hz: f64| response(&f.h, hz);
        assert!((resp(0.0) - 1.0).abs() < 1e-6);
        for k in 0..=70 { let hz = k as f64 * 100.0; let db = 20.0 * resp(hz).log10(); assert!(db.abs() < 0.05, "pass band at {hz} Hz: {db} dB"); }
        let (mut worst, mut at) = (-200.0f64, 0.0);
        let mut hz = 8000.0; while hz <= 24000.0 { let db = 20.0 * resp(hz).log10(); if db > worst { worst = db; at = hz; } hz += 25.0; }
        println!("split filter: stop band worst {worst:.1} dB at {at} Hz; -6 dB point {:.1} dB at 7500 Hz", 20.0 * resp(7500.0).log10());
        assert!(worst < -60.0, "stop band only {worst} dB at {at} Hz");
        assert!((resp(7500.0) - 0.5).abs() < 0.02, "-6 dB at the cut-off");
    }

    /// The regression this guards: the models were once given the 7.5 kHz band-split filter's output (-6 dB at 7.5 kHz,
    /// nothing left at 8 kHz), and took far more of every loud non-speech sound away than they do from a normal 16 kHz
    /// signal. Their input must keep the top octave of the band, like scipy's `resample_poly(x, 1, 3)`.
    #[test]
    fn the_models_resampler_keeps_the_top_octave_of_their_band() {
        let f = Fir::resampler();
        let db = |hz: f64| 20.0 * response(&f.h, hz).log10();
        println!("resampler: 1 kHz {:.2} dB, 6 kHz {:.2}, 7 kHz {:.2}, 7.5 kHz {:.2}, 8 kHz {:.2}, 9.5 kHz {:.1}, 12 kHz {:.1}", db(1000.0), db(6000.0), db(7000.0), db(7500.0), db(8000.0), db(9500.0), db(12000.0));
        assert!((response(&f.h, 0.0) - 1.0).abs() < 1e-6);
        for hz in [500.0, 3000.0, 6000.0] { assert!(db(hz).abs() < 0.05, "{hz} Hz: {} dB", db(hz)); }
        assert!(db(7000.0) > -0.6, "7 kHz at {} dB", db(7000.0));
        assert!(db(7500.0) > -2.5, "7.5 kHz at {} dB", db(7500.0));
        assert!((db(8000.0) + 6.0).abs() < 0.5, "-6 dB at 8 kHz, got {}", db(8000.0));
        // what folds back below 8 kHz comes from above 8 kHz: down at least 50 dB from 9.3 kHz up
        let mut hz = 9300.0; while hz <= 24000.0 { assert!(db(hz) < -50.0, "{hz} Hz at {} dB", db(hz)); hz += 50.0; }
    }

    #[test]
    fn a_7_kHz_tone_reaches_the_models_and_comes_back_with_its_level() {
        let f = Fir::resampler();
        let (mut d, mut u) = (Dec::new(), Up::new());
        let tone = |i: usize| (0.2 * (std::f64::consts::TAU * 7000.0 * i as f64 / 48000.0).sin()) as f32;
        let (mut peak_in, mut peak_out) = (0f32, 0f32);
        for k in 0..30 {
            let mut x = [0f32; FRAME]; for i in 0..FRAME { x[i] = tone(k * FRAME + i); }
            let (mut y, mut v) = ([0f32; F16], [0f32; FRAME]);
            d.run(&f, &x, &mut y); u.run(&f, &y, &mut v);
            if k >= 10 { peak_in = y.iter().fold(peak_in, |a, &b| a.max(b.abs())); peak_out = v.iter().fold(peak_out, |a, &b| a.max(b.abs())); }
        }
        println!("7 kHz tone of 0.2: the models get {peak_in:.3}, the up-sampled return is {peak_out:.3}");
        assert!(peak_in > 0.2 * 0.93, "{peak_in}");
        assert!(peak_out > 0.2 * 0.9, "{peak_out}");
    }

    #[test]
    fn decimate_then_upsample_is_a_pure_60_sample_delay_with_unity_gain() {
        let f = Fir::resampler();
        let (mut d, mut u) = (Dec::new(), Up::new());
        let n = FRAME * 40;
        let sine = |i: usize| (0.3 * (std::f64::consts::TAU * 1000.0 * i as f64 / 48000.0).sin()) as f32;
        let mut out = vec![];
        for k in 0..40 {
            let mut x = [0f32; FRAME]; for i in 0..FRAME { x[i] = sine(k * FRAME + i); }
            let (mut y, mut v) = ([0f32; F16], [0f32; FRAME]);
            d.run(&f, &x, &mut y); u.run(&f, &y, &mut v); out.extend_from_slice(&v);
        }
        let worst = (2 * DR + 200..n).map(|i| (out[i] - sine(i - 2 * DR)).abs()).fold(0f32, f32::max);
        println!("dec+up of a 1 kHz tone: worst error against the tone delayed by {} samples: {worst:.2e}", 2 * DR);
        assert!(worst < 1e-3, "{worst}");
    }

    #[test]
    fn the_band_split_is_exact_and_lines_up_with_the_models_path() {
        // xl + hi == the microphone (delayed by the split's 96), by construction; and the split's low band is the
        // microphone itself for a tone well below the cut-off
        let f = Fir::split();
        let mut sp = Split::new(); let mut dl = Delay::new(D48);
        let tone = |i: usize| (0.3 * (std::f64::consts::TAU * 440.0 * i as f64 / 48000.0).sin()) as f32;
        let mut worst = 0f32;
        for k in 0..30 {
            let mut x = [0f32; FRAME]; for i in 0..FRAME { x[i] = tone(k * FRAME + i); }
            let (mut xl, mut x96) = ([0f32; FRAME], [0f32; FRAME]);
            sp.run(&f, &x, &mut xl); dl.run(&x, &mut x96);
            if k >= 5 { for i in 0..FRAME { worst = worst.max((xl[i] - x96[i]).abs()); } }
        }
        assert!(worst < 1e-3, "a 440 Hz tone must pass the split unchanged: {worst}");
    }

    #[test]
    fn both_models_lag_the_input_by_the_assumed_number_of_samples() {
        let x16: Vec<f32> = voice(48000 * 4).chunks(3).map(|c| c[0]).collect();
        for (name, mk) in [("B", FastEnhancer::model_b as fn() -> Result<FastEnhancer, String>), ("S", FastEnhancer::model_s)] {
            let mut m = mk().unwrap();
            let mut y = vec![];
            for c in x16.chunks_exact(HOP) { let mut i = [0f32; HOP]; i.copy_from_slice(c); let mut o = [0f32; HOP]; m.process_hop(&i, &mut o); y.extend_from_slice(&o); }
            // the models take a good part of this (non-speech) signal away, so waveform correlation is weak: first find the lag
            // roughly from the envelopes over the whole range, then pin it down on the waveform within less than a pitch period
            let env = |v: &[f32]| -> Vec<f32> { (0..v.len() - 160).step_by(8).map(|i| energy(&v[i..i + 160]).sqrt() as f32).collect() };
            let (ex, ey) = (env(&x16), env(&y));
            let (coarse, _) = xcorr_lag(&ex, &ey, 0, 1000 / 8);
            let (lag, c) = xcorr_lag(&x16, &y, MODEL_LAG_16K - 40, MODEL_LAG_16K + 40);
            println!("model {name}: envelope lag {} samples, waveform lag {lag} samples at 16 kHz (normalised correlation {c:.3})", coarse * 8);
            assert!((coarse * 8).abs_diff(MODEL_LAG_16K) <= 24, "model {name}: envelope lag {}", coarse * 8);
            assert_eq!(lag, MODEL_LAG_16K, "model {name}");
        }
    }

    #[test]
    fn the_scheduler_keeps_the_fifo_fed_and_its_backlog_small() {
        let (d, pending) = needed_prefill();
        println!("prefill {d} samples at 16 kHz ({} at 48 kHz), at most {pending} hops waiting", 3 * d);
        assert!(pending as usize + 2 <= Q);
        let mut st = stage();
        run_stage(&mut st, &voice(FRAME * 600));
        assert_eq!(st.underruns, 0, "the output FIFO ran dry");
        // no frame ever runs more than the budget: replay the counters
        let mut s = Sched::default();
        for k in 0..2000usize {
            s.n_in += ((160 * (k + 1)) / HOP - (160 * k) / HOP) as u32;
            let mut spent = 0;
            while let Some(j) = s.next_job(spent) { spent += match j { Job::B(_) => COST_B, Job::S(_) => COST_S }; }
            assert!(spent <= JOB_BUDGET, "frame {k} spent {spent}");
            while s.next_combined().is_some() {}
        }
    }

    #[test]
    fn delay_samples_is_the_true_delay_of_the_output_and_of_dry() {
        let mut st = stage();
        let x = voice(FRAME * 500);
        let out = run_stage(&mut st, &x);
        let delay = st.delay_samples();
        let (lag, c) = xcorr_lag(&x[FRAME * 100..], &out[FRAME * 100..], delay - 60, delay + 60);
        println!("stage delay: reported {delay}, cross-correlation peak at {lag} (correlation {c:.3}); filters {}, models {} + fifo {} (x3 = {}), gain look-ahead {FRAME}", 2 * DR, MODEL_LAG_16K, st.prefill, 3 * (MODEL_LAG_16K + st.prefill));
        assert!(c > 0.2, "the output is the voice");
        assert!(lag.abs_diff(delay) <= 1, "reported {delay}, measured {lag}");
        // dry() is the input delayed by exactly `delay`
        let mut st = stage();
        let mut seen = vec![];
        for ch in x.chunks_exact(FRAME) { let mut f = [0f32; FRAME]; f.copy_from_slice(ch); st.process(&mut f); seen.extend_from_slice(st.dry()); }
        assert!(seen[delay..].iter().zip(&x).all(|(a, b)| a == b), "dry() is not the mic delayed by delay_samples()");
        assert!(seen[..delay].iter().all(|&v| v == 0.0));
    }

    #[test]
    fn silence_in_silence_out() {
        let mut st = stage();
        let out = run_stage(&mut st, &vec![0.0f32; FRAME * 200]);
        let peak = out.iter().fold(0f32, |a, &v| a.max(v.abs()));
        assert!(peak < 1e-4, "peak {peak}");
        assert!(st.side().1 >= 0.0);
        // and after a voice, the tail dies out
        let mut x = voice(FRAME * 100); x.extend(vec![0.0f32; FRAME * 200]);
        let out = run_stage(&mut st, &x);
        let tail = out[out.len() - FRAME * 20..].iter().fold(0f32, |a, &v| a.max(v.abs()));
        assert!(tail < 1e-3, "tail {tail}");
    }

    #[test]
    fn reset_restores_the_initial_behaviour_exactly() {
        let x = voice(FRAME * 120);
        let mut st = stage();
        let a = run_stage(&mut st, &x);
        run_stage(&mut st, &voice(FRAME * 33));
        st.reset();
        let b = run_stage(&mut st, &x);
        assert!(a == b, "output after reset() differs from a fresh stage");
    }

    #[test]
    fn mix_zero_is_the_aligned_dry_signal() {
        let mut cfg = crate::config::Ns::default(); cfg.mix = 0.0;
        let mut st = FastEnh::new(&cfg).unwrap();
        let x = voice(FRAME * 150);
        let out = run_stage(&mut st, &x);
        let d = st.delay_samples();
        assert!(out[d..].iter().zip(&x).all(|(a, b)| a == b));
    }
}
