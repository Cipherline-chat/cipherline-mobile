//! The signal processing (desktop `process.ts` + `playbackGain.ts`), over mono f32 PCM at 48 kHz.
//!
//! Pipeline ([`process_clip`]): resample to 48 kHz -> trim to the chosen window (<= 2.5 s) -> loudness
//! normalise to -16 LUFS (BS.1770 K-weighting, 400 ms blocks, -70 LUFS absolute and -10 LU relative gates)
//! -> true-peak limit to -1.5 dBTP (4x oversampled detection, look-ahead gain, never a clip) -> 15 ms
//! raised-cosine fades. Same constants and same algorithm as desktop, so a sound made here measures the
//! same on a desktop listener.
use super::{MAX_CLIP_SECONDS, MIN_CLIP_SECONDS, SAMPLE_RATE};

pub const TARGET_LUFS: f64 = -16.0;
pub const TRUE_PEAK_CEILING_DB: f64 = -1.5;
pub const FADE_MS: f64 = 15.0;
pub const MAX_NORMALIZE_GAIN_DB: f64 = 36.0;
pub const BUILTIN_PEAK: f64 = 0.8;
pub const LISTENER_MAX_LUFS: f64 = TARGET_LUFS;
const MIN_PEAK: f64 = 1e-4;

pub fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}
pub fn gain_to_db(g: f64) -> f64 {
    if g > 0.0 { 20.0 * g.log10() } else { f64::NEG_INFINITY }
}

/// Average the channels into one.
pub fn downmix(channels: &[Vec<f32>]) -> Vec<f32> {
    let Some(n) = channels.iter().map(Vec::len).min() else { return Vec::new() };
    let k = 1.0 / channels.len() as f32;
    let mut out = vec![0f32; n];
    for ch in channels {
        for i in 0..n {
            out[i] += ch[i] * k;
        }
    }
    out
}

/// Band-limited resample (Hann-windowed sinc, 24 taps per side, cut-off at the lower Nyquist).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    const HALF: i64 = 24;
    let ratio = from as f64 / to as f64;
    let cutoff = (to as f64 / from as f64).min(1.0);
    let n_out = ((x.len() as f64) / ratio).floor() as usize;
    let mut out = Vec::with_capacity(n_out);
    for i in 0..n_out {
        let t = i as f64 * ratio;
        let c = t.floor() as i64;
        let mut acc = 0f64;
        let mut wsum = 0f64;
        for j in (c - HALF + 1)..=(c + HALF) {
            let d = j as f64 - t;
            let a = d * cutoff;
            let sinc = if a.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * a).sin() / (std::f64::consts::PI * a) };
            let w = 0.5 * (1.0 + (std::f64::consts::PI * d / HALF as f64).cos());
            let k = sinc * w * cutoff;
            wsum += k;
            if j >= 0 && (j as usize) < x.len() {
                acc += x[j as usize] as f64 * k;
            }
        }
        out.push((acc / if wsum.abs() > 1e-12 { wsum } else { 1.0 }) as f32);
    }
    out
}

/// The window `[start_s, start_s + length_s)` clamped to the source and to the 2.5 s cap.
pub fn trim_window(mono: &[f32], start_s: f64, length_s: f64, rate: u32) -> Result<Vec<f32>, String> {
    if !start_s.is_finite() || !length_s.is_finite() {
        return Err("bad window".into());
    }
    let start = ((start_s * rate as f64).round().max(0.0) as usize).min(mono.len());
    let want = (length_s * rate as f64).round().max(0.0) as usize;
    let cap = (MAX_CLIP_SECONDS * rate as f64).round() as usize;
    let end = mono.len().min(start + want.min(cap));
    if end - start < (MIN_CLIP_SECONDS * rate as f64).round() as usize {
        return Err("window too short".into());
    }
    Ok(mono[start..end].to_vec())
}

#[derive(Clone, Copy)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// The two BS.1770 K-weighting stages for `fs` (libebur128's derivation).
fn k_weighting(fs: f64) -> [Biquad; 2] {
    let f0 = 1681.974450955533;
    let g = 3.999843853973347;
    let q = 0.7071752369554196;
    let mut k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let mut a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b0: (vh + vb * k / q + k * k) / a0,
        b1: 2.0 * (k * k - vh) / a0,
        b2: (vh - vb * k / q + k * k) / a0,
        a1: 2.0 * (k * k - 1.0) / a0,
        a2: (1.0 - k / q + k * k) / a0,
    };
    let f1 = 38.13547087602444;
    let q1 = 0.5003270373238773;
    k = (std::f64::consts::PI * f1 / fs).tan();
    a0 = 1.0 + k / q1 + k * k;
    let hp = Biquad { b0: 1.0, b1: -2.0, b2: 1.0, a1: 2.0 * (k * k - 1.0) / a0, a2: (1.0 - k / q1 + k * k) / a0 };
    [shelf, hp]
}

fn run_biquad(x: &[f64], f: Biquad) -> Vec<f64> {
    let mut y = vec![0f64; x.len()];
    let (mut x1, mut x2, mut y1, mut y2) = (0f64, 0f64, 0f64, 0f64);
    for i in 0..x.len() {
        let x0 = x[i];
        let y0 = f.b0 * x0 + f.b1 * x1 + f.b2 * x2 - f.a1 * y1 - f.a2 * y2;
        x2 = x1;
        x1 = x0;
        y2 = y1;
        y1 = y0;
        y[i] = y0;
    }
    y
}

fn block_loudness(mean_square: f64) -> f64 {
    -0.691 + 10.0 * mean_square.log10()
}

/// Integrated loudness in LUFS (mono). `-inf` for silence.
pub fn integrated_loudness(x: &[f32], fs: f64) -> f64 {
    if x.is_empty() {
        return f64::NEG_INFINITY;
    }
    let [shelf, hp] = k_weighting(fs);
    let xd: Vec<f64> = x.iter().map(|v| *v as f64).collect();
    let y = run_biquad(&run_biquad(&xd, shelf), hp);
    let block = (0.4 * fs).round() as usize;
    let hop = (0.1 * fs).round() as usize;
    let mean_sq = |from: usize, to: usize| y[from..to].iter().map(|v| v * v).sum::<f64>() / (to - from) as f64;
    let mut powers = Vec::new();
    if y.len() < block {
        powers.push(mean_sq(0, y.len()));
    } else {
        let mut start = 0;
        while start + block <= y.len() {
            powers.push(mean_sq(start, start + block));
            start += hop;
        }
    }
    let gated: Vec<f64> = powers.into_iter().filter(|p| *p > 0.0 && block_loudness(*p) > -70.0).collect();
    if gated.is_empty() {
        return f64::NEG_INFINITY;
    }
    let abs_mean = gated.iter().sum::<f64>() / gated.len() as f64;
    let rel_gate = block_loudness(abs_mean) - 10.0;
    let fin: Vec<f64> = gated.into_iter().filter(|p| block_loudness(*p) > rel_gate).collect();
    if fin.is_empty() {
        return f64::NEG_INFINITY;
    }
    block_loudness(fin.iter().sum::<f64>() / fin.len() as f64)
}

const OVERSAMPLE: usize = 4;
const HALF_TAPS: i64 = 6;

fn phases() -> Vec<Vec<f64>> {
    (1..OVERSAMPLE)
        .map(|p| {
            let frac = p as f64 / OVERSAMPLE as f64;
            let mut c = vec![0f64; (2 * HALF_TAPS) as usize];
            let mut sum = 0.0;
            for k in 0..c.len() {
                let j = k as i64 - HALF_TAPS + 1;
                let t = j as f64 - frac;
                let sinc = if t == 0.0 { 1.0 } else { (std::f64::consts::PI * t).sin() / (std::f64::consts::PI * t) };
                let w = 0.5 * (1.0 + (std::f64::consts::PI * t / HALF_TAPS as f64).cos());
                c[k] = sinc * w;
                sum += c[k];
            }
            for v in c.iter_mut() {
                *v /= sum;
            }
            c
        })
        .collect()
}

/// Per-sample true-peak envelope: max |value| over sample n and the interpolated points beside it.
pub fn true_peak_envelope(x: &[f32]) -> Vec<f64> {
    let n = x.len();
    let mut env: Vec<f64> = x.iter().map(|v| (*v as f64).abs()).collect();
    let ph = phases();
    for i in 0..n.saturating_sub(1) {
        for c in &ph {
            let mut v = 0f64;
            for k in 0..c.len() {
                let idx = i as i64 + k as i64 - HALF_TAPS + 1;
                if idx >= 0 && (idx as usize) < n {
                    v += x[idx as usize] as f64 * c[k];
                }
            }
            let a = v.abs();
            if a > env[i] {
                env[i] = a;
            }
            if a > env[i + 1] {
                env[i + 1] = a;
            }
        }
    }
    env
}

pub fn true_peak(x: &[f32]) -> f64 {
    true_peak_envelope(x).into_iter().fold(0.0, f64::max)
}

fn sliding_min(v: &[f64], r: usize) -> Vec<f64> {
    let n = v.len();
    let mut out = vec![0f64; n];
    let mut dq: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    let mut next = 0;
    for i in 0..n {
        let hi = (n - 1).min(i + r);
        while next <= hi {
            while dq.back().is_some_and(|b| v[*b] >= v[next]) {
                dq.pop_back();
            }
            dq.push_back(next);
            next += 1;
        }
        while dq.front().is_some_and(|f| *f + r < i) {
            dq.pop_front();
        }
        out[i] = v[*dq.front().unwrap()];
    }
    out
}

fn box_average(v: &[f64], r: usize) -> Vec<f64> {
    let n = v.len();
    let mut prefix = vec![0f64; n + 1];
    for i in 0..n {
        prefix[i + 1] = prefix[i] + v[i];
    }
    (0..n)
        .map(|i| {
            let lo = i.saturating_sub(r);
            let hi = (n - 1).min(i + r);
            (prefix[hi + 1] - prefix[lo]) / (hi - lo + 1) as f64
        })
        .collect()
}

/// Bring the true peak down to `ceiling_db` with a smooth gain envelope. Never clips.
pub fn limit_true_peak(x: &[f32], ceiling_db: f64, fs: f64) -> Vec<f32> {
    let ceiling = db_to_gain(ceiling_db);
    let r = ((0.005 * fs).round() as usize).max(1);
    let mut y = x.to_vec();
    for _ in 0..4 {
        let env = true_peak_envelope(&y);
        let mut over = false;
        let req: Vec<f64> = env
            .iter()
            .map(|e| {
                if *e > ceiling {
                    over = true;
                    ceiling / e
                } else {
                    1.0
                }
            })
            .collect();
        if !over {
            return y;
        }
        let g = box_average(&sliding_min(&req, r), r);
        y = y.iter().zip(g).map(|(s, g)| (*s as f64 * g) as f32).collect();
    }
    let tp = true_peak(&y);
    if tp > ceiling {
        let k = (ceiling / tp) * (1.0 - 1e-6);
        for v in y.iter_mut() {
            *v = (*v as f64 * k) as f32;
        }
    }
    y
}

/// Scale to `target` LUFS (gain capped at +36 dB). Err("silent") on silence.
pub fn normalize_loudness(x: &[f32], target: f64, fs: f64) -> Result<(Vec<f32>, f64), String> {
    let measured = integrated_loudness(x, fs);
    if !measured.is_finite() {
        return Err("silent".into());
    }
    let gain_db = (target - measured).min(MAX_NORMALIZE_GAIN_DB);
    let g = db_to_gain(gain_db);
    Ok((x.iter().map(|v| (*v as f64 * g) as f32).collect(), measured))
}

/// Raised-cosine fade in over the first and out over the last `fade_ms` (in place).
pub fn apply_fades(x: &mut [f32], fade_ms: f64, fs: f64) {
    let n = (x.len() / 2).min(((fade_ms / 1000.0) * fs).round() as usize);
    if n < 1 {
        return;
    }
    let len = x.len();
    for i in 0..n {
        let w = (0.5 * (1.0 - (std::f64::consts::PI * (i as f64 / n as f64)).cos())) as f32;
        x[i] *= w;
        x[len - 1 - i] *= w;
    }
}

pub struct ProcessedClip {
    pub pcm: Vec<f32>,
    pub duration_ms: i64,
    pub input_lufs: f64,
    pub output_lufs: f64,
    pub true_peak_db: f64,
}

/// The whole chain on a mono source at `rate`: resample to 48 kHz, trim, normalise, limit, fade.
/// Errors: "window too short", "silent", "bad window".
pub fn process_clip(mono: &[f32], rate: u32, start_s: f64, length_s: f64) -> Result<ProcessedClip, String> {
    let clip = trim_window(mono, start_s, length_s, rate)?;
    let clip = resample(&clip, rate, SAMPLE_RATE);
    let fs = SAMPLE_RATE as f64;
    let (out, measured) = normalize_loudness(&clip, TARGET_LUFS, fs)?;
    let mut limited = limit_true_peak(&out, TRUE_PEAK_CEILING_DB, fs);
    apply_fades(&mut limited, FADE_MS, fs);
    Ok(ProcessedClip {
        duration_ms: ((limited.len() as f64 / fs) * 1000.0).round() as i64,
        input_lufs: measured,
        output_lufs: integrated_loudness(&limited, fs),
        true_peak_db: gain_to_db(true_peak(&limited)),
        pcm: limited,
    })
}

/// Listener-side cap: gain 0..1 for decoded channels (0 = do not play), so a custom sound is never louder
/// than the built-ins whatever a modified sender put in it.
pub fn listener_gain(channels: &[Vec<f32>], rate: u32) -> f64 {
    let mono = downmix(channels);
    if mono.is_empty() {
        return 0.0;
    }
    let tp = channels.iter().map(|c| true_peak(c)).fold(0.0, f64::max);
    if tp <= MIN_PEAK {
        return 0.0;
    }
    let lufs = integrated_loudness(&mono, rate as f64);
    let by_peak = BUILTIN_PEAK / tp;
    let by_loud = if lufs.is_finite() { 10f64.powf((LISTENER_MAX_LUFS - lufs) / 20.0) } else { 1.0 };
    0f64.max(1f64.min(by_peak).min(by_loud))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, amp: f64, secs: f64, rate: u32) -> Vec<f32> {
        (0..(secs * rate as f64) as usize).map(|i| (amp * (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64).sin()) as f32).collect()
    }

    #[test]
    fn loudness_of_a_full_scale_1khz_sine_is_about_minus_3_lufs() {
        // BS.1770 reference: 0 dBFS 1 kHz sine = -3.01 LUFS (K-weighting ~ +0.7 dB at 1 kHz, mono).
        let l = integrated_loudness(&sine(1000.0, 1.0, 2.0, 48_000), 48_000.0);
        assert!((l - -3.0).abs() < 1.0, "{l}");
        assert_eq!(integrated_loudness(&vec![0.0; 48_000], 48_000.0), f64::NEG_INFINITY);
    }

    #[test]
    fn process_hits_the_target_and_the_ceiling() {
        let quiet = sine(440.0, 0.02, 3.0, 44_100);
        let c = process_clip(&quiet, 44_100, 0.2, 2.5).unwrap();
        assert!((c.duration_ms - 2500).abs() <= 1);
        // A pure sine at -16 LUFS has a ~-13 dBFS peak: no limiting, loudness lands on target.
        assert!((c.output_lufs - TARGET_LUFS).abs() < 0.5, "{}", c.output_lufs);
        assert!(c.true_peak_db <= TRUE_PEAK_CEILING_DB + 0.01);
        // A hot, peaky clip is limited to the ceiling, not clipped.
        let mut peaky = sine(300.0, 0.05, 2.0, 48_000);
        for i in (0..peaky.len()).step_by(4800) {
            peaky[i] = 1.0;
        }
        let c = process_clip(&peaky, 48_000, 0.0, 2.0).unwrap();
        assert!(c.true_peak_db <= TRUE_PEAK_CEILING_DB + 0.01, "{}", c.true_peak_db);
        // Fades: first and last samples are silent.
        assert!(c.pcm[0].abs() < 1e-6 && c.pcm[c.pcm.len() - 1].abs() < 1e-6);
    }

    #[test]
    fn errors_match_desktop() {
        assert_eq!(process_clip(&vec![0.0; 48_000], 48_000, 0.0, 1.0).err().as_deref(), Some("silent"));
        assert_eq!(process_clip(&sine(440.0, 0.5, 1.0, 48_000), 48_000, 0.9, 1.0).err().as_deref(), Some("window too short"));
        assert_eq!(process_clip(&sine(440.0, 0.5, 1.0, 48_000), 48_000, f64::NAN, 1.0).err().as_deref(), Some("bad window"));
    }

    #[test]
    fn window_is_clamped_to_two_and_a_half_seconds() {
        let x = sine(440.0, 0.5, 6.0, 48_000);
        assert_eq!(trim_window(&x, 1.0, 5.0, 48_000).unwrap().len(), 120_000);
    }

    #[test]
    fn resample_preserves_a_tone() {
        let x = sine(1000.0, 0.5, 1.0, 44_100);
        let y = resample(&x, 44_100, 48_000);
        assert!((y.len() as i64 - 48_000).abs() <= 1);
        let tp = true_peak(&y[200..y.len() - 200]);
        assert!((tp - 0.5).abs() < 0.03, "{tp}");
        // Down-sampling band-limits: a 20 kHz tone at 48k vanishes at 16k.
        let hi = sine(20_000.0, 0.5, 0.5, 48_000);
        let lo = resample(&hi, 48_000, 16_000);
        assert!(lo[100..lo.len() - 100].iter().map(|v| v.abs()).fold(0.0, f32::max) < 0.05);
    }

    #[test]
    fn listener_cap_never_amplifies_and_mutes_silence() {
        let loud = vec![sine(440.0, 1.0, 1.0, 48_000)];
        let g = listener_gain(&loud, 48_000);
        assert!(g > 0.0 && g < 1.0, "{g}");
        assert_eq!(listener_gain(&[vec![0.0; 4800]], 48_000), 0.0);
        let quiet = vec![sine(440.0, 0.05, 1.0, 48_000)];
        assert_eq!(listener_gain(&quiet, 48_000), 1.0);
    }
}
