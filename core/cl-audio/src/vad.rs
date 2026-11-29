//! Speech detector: "is this a person talking?" as a probability, about 31 times a second.
//!
//! RNNoise's own speech probability calls a crisp bag, a crunch or a keyboard "speech" as readily as a voice, so the
//! auto gain learned from eating and the pause mute opened for it (call report 91741d99, 2026-11-21). This is the
//! Silero VAD network (v6, 16 kHz; MIT licence, weights in `assets/silero_vad_16k.bin`, see `assets/README.md`)
//! written out by hand: an STFT, four small convolutions, one LSTM step and a sigmoid per 32 ms window. No runtime
//! and no dependency, so it is the same code in the page (wasm) and in the Rust host. About 0.7 M multiply-adds per
//! window; checked against the reference runtime in `tests/vad.rs`.
use crate::FRAME;

const BLOB: &[u8] = include_bytes!("../assets/silero_vad_16k.bin");
const WIN: usize = 512; // new samples per window at 16 kHz (32 ms)
const CTX: usize = 64; // samples of the previous window in front of it
const NFFT: usize = 256;
const HOP: usize = 128;
const BINS: usize = 129;
const H: usize = 128;
/// 48 kHz -> 16 kHz: windowed-sinc low-pass, cut-off 7 kHz, then every third sample.
const TAPS: usize = 48;

struct Conv { w: Vec<f32>, b: Vec<f32>, co: usize, ci: usize, stride: usize }
impl Conv {
    /// `x`: `ci` channels of `t` samples, channel-major. Kernel 3, padding 1.
    fn run(&self, x: &[f32], t: usize, out: &mut Vec<f32>) -> usize {
        let to = (t + 2 - 3) / self.stride + 1;
        out.clear(); out.resize(self.co * to, 0.0);
        for o in 0..self.co {
            let w = &self.w[o * self.ci * 3..(o + 1) * self.ci * 3];
            for k in 0..to {
                let mut acc = self.b[o];
                for tap in 0..3 {
                    let pos = k * self.stride + tap; // index into the padded input
                    if pos == 0 || pos > t { continue; }
                    let col = pos - 1;
                    let mut s = 0.0f32;
                    for c in 0..self.ci { s += w[c * 3 + tap] * x[c * t + col]; }
                    acc += s;
                }
                out[o * to + k] = acc.max(0.0);
            }
        }
        to
    }
}

pub(crate) struct SpeechDetector {
    basis: Vec<f32>, conv: [Conv; 4], wi: Vec<f32>, wr: Vec<f32>, bias: Vec<f32>, dw: Vec<f32>, db: f32,
    h: [f32; H], c: [f32; H],
    lp: [f32; TAPS], hist: [f32; TAPS], hpos: usize, phase: usize,
    buf: [f32; CTX + WIN], fill: usize,
    a: Vec<f32>, b: Vec<f32>,
    /// probability of the last finished window
    pub prob: f32,
}

fn sigmoid(v: f32) -> f32 { 1.0 / (1.0 + (-v).exp()) }

impl SpeechDetector {
    pub fn new() -> Self {
        let f: Vec<f32> = BLOB.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let mut o = 0usize;
        let mut take = |n: usize| { let v = f[o..o + n].to_vec(); o += n; v };
        let basis = take(2 * BINS * NFFT);
        let mut mk = |co: usize, ci: usize, stride: usize| Conv { w: take(co * ci * 3), b: take(co), co, ci, stride };
        let conv = [mk(128, BINS, 1), mk(64, 128, 2), mk(64, 64, 2), mk(128, 64, 1)];
        let (wi, wr, bias, dw, db) = (take(4 * H * H), take(4 * H * H), take(8 * H), take(H), take(1)[0]);
        debug_assert_eq!(o, f.len(), "speech detector weights: unexpected size");
        let mut lp = [0f32; TAPS];
        let fc = 7000.0 / 48000.0;
        let mut sum = 0.0;
        for (i, v) in lp.iter_mut().enumerate() {
            let m = i as f32 - (TAPS as f32 - 1.0) / 2.0;
            let sinc = if m.abs() < 1e-6 { 2.0 * fc } else { (2.0 * std::f32::consts::PI * fc * m).sin() / (std::f32::consts::PI * m) };
            let win = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * (i as f32 + 0.5) / TAPS as f32).cos();
            *v = sinc * win; sum += *v;
        }
        for v in lp.iter_mut() { *v /= sum; }
        Self { basis, conv, wi, wr, bias, dw, db, h: [0.0; H], c: [0.0; H], lp, hist: [0.0; TAPS], hpos: 0, phase: 0, buf: [0.0; CTX + WIN], fill: CTX, a: Vec::new(), b: Vec::new(), prob: 0.0 }
    }

    pub fn reset(&mut self) { self.h = [0.0; H]; self.c = [0.0; H]; self.hist = [0.0; TAPS]; self.buf = [0.0; CTX + WIN]; self.fill = CTX; self.phase = 0; self.prob = 0.0; }

    /// Feed one 10 ms frame of the microphone at 48 kHz. Returns true when a window finished and `prob` is new.
    pub fn push(&mut self, frame: &[f32; FRAME]) -> bool {
        let mut fresh = false;
        for &s in frame.iter() {
            self.hist[self.hpos] = s; self.hpos = (self.hpos + 1) % TAPS;
            self.phase += 1;
            if self.phase < 3 { continue; }
            self.phase = 0;
            let mut acc = 0.0f32;
            for k in 0..TAPS { acc += self.lp[k] * self.hist[(self.hpos + k) % TAPS]; }
            self.buf[self.fill] = acc; self.fill += 1;
            if self.fill == CTX + WIN {
                let w = self.buf;
                self.prob = self.window(&w);
                self.buf.copy_within(WIN.., 0); self.fill = CTX;
                fresh = true;
            }
        }
        fresh
    }

    /// One window: `CTX` old + `WIN` new samples at 16 kHz. Public to the crate for the reference test.
    pub(crate) fn window(&mut self, w: &[f32; CTX + WIN]) -> f32 {
        // reflect-pad 64 on the right, 4 STFT frames of 256 with hop 128, magnitude
        let mut wp = [0f32; CTX + WIN + 64];
        wp[..CTX + WIN].copy_from_slice(w);
        for j in 0..64 { wp[CTX + WIN + j] = w[CTX + WIN - 2 - j]; }
        const T: usize = 4;
        self.a.clear(); self.a.resize(BINS * T, 0.0);
        for t in 0..T {
            let seg = &wp[t * HOP..t * HOP + NFFT];
            for k in 0..BINS {
                let (re, im) = (&self.basis[k * NFFT..(k + 1) * NFFT], &self.basis[(BINS + k) * NFFT..(BINS + k + 1) * NFFT]);
                let (mut r, mut i) = (0.0f32, 0.0f32);
                for n in 0..NFFT { r += re[n] * seg[n]; i += im[n] * seg[n]; }
                self.a[k * T + t] = (r * r + i * i).sqrt();
            }
        }
        let mut t = T;
        let (mut x, mut y) = (std::mem::take(&mut self.a), std::mem::take(&mut self.b));
        for cv in self.conv.iter() { t = cv.run(&x, t, &mut y); std::mem::swap(&mut x, &mut y); }
        debug_assert_eq!(t, 1);
        // one LSTM step (gate order: input, output, forget, cell)
        let mut g = [0f32; 4 * H];
        for (r, gv) in g.iter_mut().enumerate() {
            let (wi, wr) = (&self.wi[r * H..(r + 1) * H], &self.wr[r * H..(r + 1) * H]);
            let mut acc = self.bias[r] + self.bias[4 * H + r];
            for k in 0..H { acc += wi[k] * x[k] + wr[k] * self.h[k]; }
            *gv = acc;
        }
        let mut out = self.db;
        for k in 0..H {
            let (i, o, f, c) = (sigmoid(g[k]), sigmoid(g[H + k]), sigmoid(g[2 * H + k]), g[3 * H + k].tanh());
            self.c[k] = f * self.c[k] + i * c;
            self.h[k] = o * self.c[k].tanh();
            out += self.dw[k] * self.h[k].max(0.0);
        }
        self.a = x; self.b = y;
        sigmoid(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference runtime's output (onnxruntime 1.32, silero_vad_v6.onnx) for the same 40 windows.
    const REF: [f32; 40] = [0.19615, 0.08014, 0.02883, 0.01182, 0.00608, 0.00434, 0.00621, 0.00356, 0.00256, 0.00297, 0.00290, 0.00173, 0.00165, 0.00154, 0.00142, 0.00130, 0.00149, 0.00175, 0.00164, 0.00278, 0.00310, 0.00334, 0.00316, 0.00229, 0.00224, 0.00077, 0.00058, 0.00131, 0.00124, 0.00122, 0.00127, 0.00153, 0.00196, 0.00119, 0.00077, 0.00048, 0.00038, 0.00057, 0.00129, 0.00170];

    #[test]
    fn matches_the_reference_runtime() {
        let x: Vec<f32> = (0..WIN * 40 + CTX).map(|i| { let t = i as f64 / 16000.0; let tau = std::f64::consts::TAU;
            (0.2 * (tau * 140.0 * t).sin() * (1.0 + 0.5 * (tau * 3.0 * t).sin()) + 0.05 * (tau * 900.0 * t).sin() + 0.01 * (tau * 3777.0 * t).sin()) as f32 }).collect();
        let mut d = SpeechDetector::new();
        for (i, want) in REF.iter().enumerate() {
            let mut w = [0f32; CTX + WIN]; w.copy_from_slice(&x[i * WIN..i * WIN + CTX + WIN]);
            let got = d.window(&w);
            assert!((got - want).abs() < 2e-4, "window {i}: {got} vs {want}");
        }
    }

    #[test]
    fn a_window_finishes_every_32_ms_and_silence_is_not_speech() {
        let mut d = SpeechDetector::new();
        let mut n = 0;
        for _ in 0..320 { if d.push(&[0.0; FRAME]) { n += 1; assert!(d.prob < 0.1, "silence scored {}", d.prob); } }
        assert_eq!(n, 100, "3.2 s is 100 windows");
    }
}
