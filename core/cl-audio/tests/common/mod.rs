//! Shared test helpers. EVERY signal here is synthesised in code: no recorded voice is ever used or committed.
#![allow(dead_code, clippy::needless_range_loop)]
use cl_audio::{Engine, NoiseProfile, Settings, FRAME};

pub struct Rng(u64);
impl Rng {
    pub fn new(seed: u64) -> Self { Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1) }
    pub fn next_u32(&mut self) -> u32 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17; (self.0 >> 32) as u32 }
    /// uniform in [-1, 1)
    pub fn uni(&mut self) -> f32 { (self.next_u32() as f32 / 2147483648.0) - 1.0 }
    /// roughly gaussian (sum of 4 uniforms), unit variance
    pub fn gauss(&mut self) -> f32 { (self.uni() + self.uni() + self.uni() + self.uni()) * 0.866 }
}

struct Biquad { b0: f64, b1: f64, b2: f64, a1: f64, a2: f64, z1: f64, z2: f64 }
impl Biquad {
    /// 2-pole resonator, unity gain at DC-ish normalisation `1 - r`
    fn resonator(fc: f64, bw: f64, rate: f64) -> Self {
        let r = (-std::f64::consts::PI * bw / rate).exp();
        let th = 2.0 * std::f64::consts::PI * fc / rate;
        Self { b0: 1.0 - r, b1: 0.0, b2: 0.0, a1: -2.0 * r * th.cos(), a2: r * r, z1: 0.0, z2: 0.0 }
    }
    fn set(&mut self, fc: f64, bw: f64, rate: f64) { let n = Self::resonator(fc, bw, rate); self.b0 = n.b0; self.a1 = n.a1; self.a2 = n.a2; }
    fn tick(&mut self, x: f64) -> f64 { let y = self.b0 * x + self.z1; self.z1 = self.b1 * x - self.a1 * y + self.z2; self.z2 = self.b2 * x - self.a2 * y; y }
}

pub struct Speech { pub samples: Vec<f32>, pub active: Vec<bool>, pub rate: u32 }

const VOWELS: [(f64, f64, f64); 5] = [(730.0, 1090.0, 2440.0), (500.0, 1300.0, 2500.0), (570.0, 840.0, 2410.0), (450.0, 1100.0, 2300.0), (400.0, 1500.0, 2500.0)];

/// Speech-like signal: glottal pulse train (gliding 100-150 Hz pitch with jitter) through three gliding formant
/// resonators, 4 syllables/s with raised-cosine envelopes and a pause every 6th syllable, plus breath noise;
/// room noise `snr_db` below the active speech level is added. `active_dbfs` is the RMS over active samples.
pub fn speech(seconds: f32, rate: u32, active_dbfs: f32, snr_db: f32, seed: u64) -> Speech {
    let n = (seconds * rate as f32) as usize;
    let r = rate as f64;
    let mut rng = Rng::new(seed);
    let mut f = [Biquad::resonator(700.0, 90.0, r), Biquad::resonator(1100.0, 110.0, r), Biquad::resonator(2400.0, 140.0, r)];
    let mut x = vec![0f32; n];
    let mut active = vec![false; n];
    let (mut phase, mut tilt) = (0.0f64, 0.0f64);
    let tilt_a = 1.0 - (-2.0 * std::f64::consts::PI * 3300.0 / r).exp();
    let breath_a = 0.04 * (r / 48000.0).sqrt();
    let syl = 0.24f64; // syllable period
    for i in 0..n {
        let t = i as f64 / r;
        let k = (t / syl).floor() as usize;
        let pos = t - k as f64 * syl;
        let dur = 0.21;
        let pause = k % 7 == 6;
        let edge = 0.05; // tukey window: 50 ms raised-cosine edges, flat top
        let env = if pause || pos >= dur || t < 0.02 { 0.0 } else if pos < edge { 0.5 - 0.5 * (std::f64::consts::PI * pos / edge).cos() } else if pos > dur - edge { 0.5 - 0.5 * (std::f64::consts::PI * (dur - pos) / edge).cos() } else { 1.0 };
        active[i] = env > 0.7;
        // formants glide towards this syllable's vowel over the first 40 ms
        let vi = |kk: usize| VOWELS[(kk * 7 + seed as usize) % 5];
        let (v, vp) = (vi(k), vi(k.saturating_sub(1)));
        let a = (pos / 0.04).min(1.0);
        let (f1, f2, f3) = (vp.0 + (v.0 - vp.0) * a, vp.1 + (v.1 - vp.1) * a, vp.2 + (v.2 - vp.2) * a);
        if i % 32 == 0 { f[0].set(f1, 90.0, r); f[1].set(f2, 110.0, r); f[2].set(f3, 140.0, r); }
        let f0 = 125.0 + 22.0 * (2.0 * std::f64::consts::PI * 0.7 * t).sin() + 8.0 * (2.0 * std::f64::consts::PI * 3.1 * t).sin() - 6.0 * (pos / dur);
        phase += f0 / r;
        let mut e = 0.0;
        if phase >= 1.0 { phase -= 1.0; e = 1.0 + 0.02 * rng.uni() as f64; }
        e += breath_a * rng.gauss() as f64; // breath (constant spectral density across rates)
        tilt += tilt_a * (e - tilt); // glottal spectral tilt (corner ~3.3 kHz at any rate)
        let mut y = tilt;
        for b in f.iter_mut() { y = b.tick(y); }
        x[i] = (y * env) as f32;
    }
    // calibrate: RMS over active samples = active_dbfs
    let (mut s, mut c) = (0f64, 0usize);
    for i in 0..n { if active[i] { s += (x[i] as f64).powi(2); c += 1; } }
    let rms = (s / c.max(1) as f64).sqrt().max(1e-12);
    let g = 10f64.powf(active_dbfs as f64 / 20.0) / rms;
    let noise_amp = 10f64.powf((active_dbfs as f64 - snr_db as f64) / 20.0);
    let mut lp = 0.0f64;
    let room_a = 1.0 - (-2.0 * std::f64::consts::PI * 8000.0 / r).exp();
    let rate_scale = (r / 48000.0).sqrt(); // same noise density in the audible band whatever the sample rate
    for i in 0..n {
        lp += room_a * (rng.gauss() as f64 - lp); // slightly coloured room noise
        x[i] = (x[i] as f64 * g + lp * 1.4 * noise_amp * rate_scale) as f32;
    }
    Speech { samples: x, active, rate }
}

pub fn dbfs_of_power(p: f64) -> f32 { (10.0 * (p + 1e-12).log10()) as f32 }
pub fn rms_dbfs(x: &[f32]) -> f32 { dbfs_of_power(x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>() / x.len().max(1) as f64) }

/// RMS (dBFS) of `out` (48 kHz) over samples whose time-aligned INPUT sample was speech-active, within [t0, t1) seconds of input time.
pub fn active_level(out: &[f32], sp: &Speech, delay: usize, t0: f32, t1: f32) -> f32 {
    let (mut s, mut c) = (0f64, 0usize);
    for (j, &v) in out.iter().enumerate() {
        if j < delay { continue; }
        let ti = (j - delay) as f64 / 48000.0;
        if ti < t0 as f64 || ti >= t1 as f64 { continue; }
        let i = (ti * sp.rate as f64) as usize;
        if i < sp.active.len() && sp.active[i] { s += (v as f64).powi(2); c += 1; }
    }
    dbfs_of_power(s / c.max(1) as f64)
}

/// As [`active_level`], over the samples whose input was NOT speech-active (the room between words).
pub fn inactive_level(out: &[f32], sp: &Speech, delay: usize, t0: f32, t1: f32) -> f32 {
    let (mut s, mut c) = (0f64, 0usize);
    for (j, &v) in out.iter().enumerate() {
        if j < delay { continue; }
        let ti = (j - delay) as f64 / 48000.0;
        if ti < t0 as f64 || ti >= t1 as f64 { continue; }
        let i = (ti * sp.rate as f64) as usize;
        if i < sp.active.len() && !sp.active[i] { s += (v as f64).powi(2); c += 1; }
    }
    dbfs_of_power(s / c.max(1) as f64)
}

pub fn settings(noise: NoiseProfile) -> Settings { Settings { noise, ..Settings::default() } }

/// Optional DFN3 low-delay model (36 MB, never committed): path in CL_AUDIO_STRONG_MODEL.
pub fn engine(noise: NoiseProfile, rate: u32) -> Engine { engine_with(&settings(noise), rate) }
pub fn engine_with(s: &Settings, rate: u32) -> Engine {
    cl_audio::testing::assume_speech(true); // synthetic voice: see cl_audio::testing
    let mut e = Engine::new(s, rate).expect("engine");
    if s.noise == NoiseProfile::Strong {
        if let Ok(p) = std::env::var("CL_AUDIO_STRONG_MODEL") { e.set_strong_model(std::fs::read(p).expect("model file")).expect("model"); }
    }
    e
}

/// Push `x` in blocks of `block` samples, collecting all output.
pub fn run(e: &mut Engine, x: &[f32], block: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(x.len() * 48000 / 8000 + FRAME);
    for c in x.chunks(block) { e.push_into(c, &mut out); }
    out
}

pub fn all_finite_unit(x: &[f32]) -> bool { x.iter().all(|v| v.is_finite() && v.abs() <= 1.0) }

/// The same acoustic scene as `sp` (a 48 kHz capture) as a device running at `rate` would capture it:
/// band-limited (high-quality sinc) to rate/2. Avoids synthesising each rate separately (which changes the spectrum).
pub fn at_rate(sp: &Speech, rate: u32) -> Speech {
    use rubato::{Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction};
    assert_eq!(sp.rate, 48000);
    if rate == 48000 { return Speech { samples: sp.samples.clone(), active: sp.active.clone(), rate }; }
    let p = SincInterpolationParameters { sinc_len: 256, f_cutoff: 0.95, interpolation: SincInterpolationType::Cubic, oversampling_factor: 256, window: WindowFunction::BlackmanHarris2 };
    let mut r = SincFixedIn::<f64>::new(rate as f64 / 48000.0, 1.0, p, 4800, 1).expect("resampler");
    let x: Vec<f64> = sp.samples.iter().map(|&v| v as f64).collect();
    let mut out: Vec<f32> = Vec::new();
    let mut pos = 0;
    while pos + r.input_frames_next() <= x.len() {
        let n = r.input_frames_next();
        let o = r.process(&[&x[pos..pos + n]], None).expect("resample");
        out.extend(o[0].iter().map(|&v| v as f32));
        pos += n;
    }
    let d = r.output_delay();
    let out: Vec<f32> = out.into_iter().skip(d).collect();
    let n = out.len();
    let active = (0..n).map(|i| sp.active[(i as u64 * 48000 / rate as u64) as usize]).collect();
    Speech { samples: out, active, rate }
}

/// Concatenate speech segments (same rate) into one stream; `masks` stay aligned.
pub fn concat(parts: &[Speech]) -> Speech {
    let rate = parts[0].rate;
    let mut samples = vec![]; let mut active = vec![];
    for p in parts { assert_eq!(p.rate, rate); samples.extend_from_slice(&p.samples); active.extend_from_slice(&p.active); }
    Speech { samples, active, rate }
}

/// Hard-clip to full scale, as an ADC would (a hot mic cannot exceed 1.0).
pub fn clipped(mut sp: Speech) -> Speech { for v in &mut sp.samples { *v = v.clamp(-1.0, 1.0); } sp }
