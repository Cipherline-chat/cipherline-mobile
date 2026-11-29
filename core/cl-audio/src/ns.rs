//! Noise-model stages that run before the AGC: classic RNNoise (`nnnoiseless`) and, with the `dfn` feature,
//! DeepFilterNet 3. Plus the VAD side-chain and the loud-voice "guard".
use crate::{config::Ns, FRAME};
use nnnoiseless::DenoiseState;

pub(crate) trait NsStage {
    fn process(&mut self, frame: &mut [f32; FRAME]);
    /// Nominal algorithmic delay in samples.
    fn delay_samples(&self) -> usize;
    /// fully-denoised signal + speech probability for the leveller's detector
    fn side(&self) -> (&[f32; FRAME], f32);
    /// unprocessed input, time-aligned with the stage's output
    fn dry(&self) -> &[f32; FRAME];
    /// RNNoise speech probability of the unprocessed (dry) input, where the stage computes it (the Strong watchdog's "is this a voice" test)
    fn dry_vad(&self) -> f32 { 0.0 }
    /// the microphone changed: drop adapted state where that is cheap (RNNoise); stages that cannot keep theirs
    fn reset(&mut self) {}
}

pub(crate) struct Rnnoise { st: Box<DenoiseState<'static>>, mix: f32, inb: [f32; FRAME], outb: [f32; FRAME], dry: [f32; FRAME], dry_al: [f32; FRAME], wet: [f32; FRAME], vad: f32 }
impl Rnnoise {
    pub fn new(cfg: &Ns) -> Self {
        Self { st: DenoiseState::new(), mix: cfg.mix.clamp(0.0, 1.0), inb: [0.0; FRAME], outb: [0.0; FRAME], dry: [0.0; FRAME], dry_al: [0.0; FRAME], wet: [0.0; FRAME], vad: 0.0 }
    }
}
impl NsStage for Rnnoise {
    fn process(&mut self, frame: &mut [f32; FRAME]) {
        for i in 0..FRAME { self.inb[i] = frame[i] * 32768.0; }
        self.vad = self.st.process_frame(&mut self.outb, &self.inb);
        for i in 0..FRAME {
            self.wet[i] = self.outb[i] / 32768.0;
            let d = self.dry[i]; self.dry[i] = frame[i]; self.dry_al[i] = d; // dry path delayed one frame to line up with the model's output
            frame[i] = self.mix * self.wet[i] + (1.0 - self.mix) * d;
        }
    }
    fn delay_samples(&self) -> usize { 0 }
    fn reset(&mut self) { self.st = DenoiseState::new(); self.vad = 0.0; }
    fn side(&self) -> (&[f32; FRAME], f32) { (&self.wet, self.vad) }
    fn dry(&self) -> &[f32; FRAME] { &self.dry_al }
}

/// VAD side-chain: RNNoise speech probability, audio untouched.
pub(crate) struct Vad { st: Box<DenoiseState<'static>>, inb: [f32; FRAME], outb: [f32; FRAME] }
impl Vad {
    pub fn new() -> Self { Self { st: DenoiseState::new(), inb: [0.0; FRAME], outb: [0.0; FRAME] } }
    pub fn prob(&mut self, frame: &[f32]) -> f32 {
        for i in 0..FRAME { self.inb[i] = frame[i] * 32768.0; }
        self.st.process_frame(&mut self.outb, &self.inb)
    }
}

/// DeepFilterNet 3 (libDF, tract runtime), mono, hop 480 @ 48 kHz.
#[cfg(feature = "dfn-core")]
pub(crate) struct Dfn3 {
    df: df::tract::DfTract, mix: f32, vad_st: Vad, dry_vad_st: Vad, dry_vad: f32,
    inb: ndarray::Array2<f32>, outb: ndarray::Array2<f32>,
    dry: Vec<f32>, dpos: usize, delay: usize, // dry delay line, length = model delay
    wet: [f32; FRAME], vad: f32, dry_al: [f32; FRAME],
}
#[cfg(feature = "dfn-core")]
impl Dfn3 {
    /// `model`: tar.gz bytes of a DFN3 ONNX model, or None for the bundled standard model.
    pub fn new(cfg: &Ns, model: Option<&[u8]>) -> Result<Self, String> {
        use df::tract::{DfParams, DfTract, RuntimeParams};
        let mut rp = RuntimeParams::default_with_ch(1);
        // default_with_ch has atten_lim_db = 100 (= effectively unlimited); a user limit overrides it.
        if let Some(a) = cfg.atten_lim_db { if !(a >= 0.0) { return Err("ns.atten_lim_db must be >= 0".into()); } rp = rp.with_atten_lim(a); }
        if cfg.post_filter { rp = rp.with_post_filter(0.02); } else { rp.post_filter = false; }
        let dfp = match model { Some(b) => DfParams::from_bytes(b).map_err(|e| format!("dfn model: {e:#}"))?, None => {
            #[cfg(feature = "dfn")]
            { DfParams::default() }
            #[cfg(not(feature = "dfn"))]
            { return Err("no DeepFilterNet model supplied (this build bundles none)".into()); }
        } };
        let df = DfTract::new(dfp, &rp).map_err(|e| format!("dfn3 init: {e:#}"))?;
        let delay = df.fft_size - df.hop_size + df.lookahead * df.hop_size;
        if df.hop_size != FRAME { return Err(format!("dfn3 hop {} != {FRAME}", df.hop_size)); }
        Ok(Self { df, mix: cfg.mix.clamp(0.0, 1.0), vad_st: Vad::new(), dry_vad_st: Vad::new(), dry_vad: 0.0, inb: ndarray::Array2::zeros((1, FRAME)), outb: ndarray::Array2::zeros((1, FRAME)),
                  dry: vec![0.0; delay.max(1)], delay, dpos: 0, wet: [0.0; FRAME], vad: 0.0, dry_al: [0.0; FRAME] })
    }
}
#[cfg(feature = "dfn-core")]
impl NsStage for Dfn3 {
    fn process(&mut self, frame: &mut [f32; FRAME]) {
        for (d, s) in self.inb.iter_mut().zip(frame.iter()) { *d = *s; }
        if self.df.process(self.inb.view(), self.outb.view_mut()).is_err() {
            for (d, s) in self.outb.iter_mut().zip(frame.iter()) { *d = *s; }
        }
        for (d, s) in self.wet.iter_mut().zip(self.outb.iter()) { *d = *s; }
        self.vad = self.vad_st.prob(&self.wet);
        let n = self.dry.len();
        for i in 0..FRAME {
            let d = if self.delay == 0 { frame[i] } else { let d = self.dry[self.dpos]; self.dry[self.dpos] = frame[i]; self.dpos += 1; if self.dpos == n { self.dpos = 0; } d };
            self.dry_al[i] = d;
            frame[i] = self.mix * self.wet[i] + (1.0 - self.mix) * d;
        }
        self.dry_vad = self.dry_vad_st.prob(&self.dry_al);
    }
    fn dry_vad(&self) -> f32 { self.dry_vad }
    fn delay_samples(&self) -> usize { self.delay }
    fn side(&self) -> (&[f32; FRAME], f32) { (&self.wet, self.vad) }
    fn dry(&self) -> &[f32; FRAME] { &self.dry_al }
}

/// Loud-sound protection: a shout or yell far above the normal voice level is passed around the noise model.
/// It must also be voiced (periodic, 70-500 Hz pitch), so bangs, typing and broadband noise never qualify.
pub(crate) struct Guard { margin: f32, min_cut: f32, reference: Option<f32>, m: f32, hist: [f32; 160], voiced_run: u32, hold: u32, pub last: f32, pub last_per: f32 }
fn fdb(x: &[f32]) -> f32 { let p: f64 = x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len() as f64; (10.0 * (p + 1e-12).log10()) as f32 }
impl Guard {
    pub fn new(cfg: &Ns) -> Self { Self { margin: cfg.guard_margin_db, min_cut: cfg.guard_min_cut_db, reference: None, m: 0.0, hist: [0.0; 160], voiced_run: 0, hold: 0, last: 0.0, last_per: 0.0 } }
    /// normalised autocorrelation peak over 70..500 Hz on the last 20 ms, decimated to 8 kHz
    fn periodicity(&mut self, dry: &[f32]) -> f32 {
        self.hist.copy_within(80.., 0);
        for k in 0..80 { let mut a = 0.0; for j in 0..6 { a += dry[k * 6 + j]; } self.hist[80 + k] = a / 6.0; }
        let mean = self.hist.iter().sum::<f32>() / 160.0;
        let mut x = [0f32; 160];
        for (d, s) in x.iter_mut().zip(self.hist.iter()) { *d = s - mean; }
        let mut best = 0.0f32;
        for lag in 16..=114 { let mut r = 0.0; let mut e1 = 0.0; let mut e2 = 0.0; for i in 0..(160 - lag) { r += x[i] * x[i + lag]; e1 += x[i] * x[i]; e2 += x[i + lag] * x[i + lag]; } let v = r / ((e1 * e2).sqrt() + 1e-12); if v > best { best = v; } }
        best
    }
    /// the microphone changed: forget the learned normal voice level
    pub fn reset(&mut self) { self.reference = None; self.voiced_run = 0; self.hold = 0; self.last_per = 0.0; }
    /// the tracked normal speech level of the (dry) input in dBFS, once speech was heard
    pub fn reference_db(&self) -> Option<f32> { self.reference }
    pub fn apply(&mut self, frame: &mut [f32; FRAME], dry: &[f32; FRAME], wet: &[f32; FRAME], vad: f32) {
        let (d, w) = (fdb(dry), fdb(wet));
        let per = self.periodicity(dry);
        self.last_per = per;
        if vad >= 0.6 && d > -80.0 { self.reference = Some(match self.reference { None => d, Some(r) => r + 0.01 * (d - r) }); } // ~1 s of speech
        let thr = match self.reference { Some(r) => (r + self.margin).max(-40.0), None => -20.0 };
        let loud = d > thr;
        if loud && per >= 0.55 { self.voiced_run += 1; } else if !loud { self.voiced_run = 0; } else { self.voiced_run = self.voiced_run.saturating_sub(1); }
        if self.voiced_run >= 3 { self.hold = 25; } else if self.hold > 0 && loud { self.hold -= 1; } else { self.hold = 0; }
        let want = if self.hold > 0 && w < d - self.min_cut { 1.0 } else { 0.0 };
        let m0 = self.m;
        self.m = if want > m0 { 1.0 } else { (m0 - 10.0 / 150.0).max(0.0) }; // instant open, 150 ms release
        self.last = self.m;
        if m0 > 0.0 || self.m > 0.0 {
            for i in 0..FRAME { let t = (i + 1) as f32 / FRAME as f32; let m = m0 + (self.m - m0) * t; frame[i] += m * (dry[i] - frame[i]); }
        }
    }
}
