//! The piece a client actually calls: accepts audio at ANY sample rate in ANY block size, guards against bad
//! samples, converts to 48 kHz / 10 ms frames for the chain, and returns processed 48 kHz audio.
use crate::chain::Chain;
use crate::config::{Config, NsKind};
use crate::error::Error;
use crate::{profiles, FRAME};
use rubato::{FftFixedInOut, Resampler};
use std::sync::Arc;

/// Which noise model runs before the leveller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoiseProfile {
    /// No noise suppression (leveller + AGC only).
    Off,
    /// Classic RNNoise. Cheap (works in wasm). Default.
    #[default]
    Light,
    /// DeepFilterNet 3 low-delay model. Needs the `dfn` feature AND model bytes via
    /// [`Engine::set_strong_model`]; without the bytes it falls back to `StrongStd`.
    Strong,
    /// DeepFilterNet 3 standard bundled model, attenuation limited to 30 dB. Needs the `dfn` feature;
    /// without it the engine falls back to `Light`.
    StrongStd,
}

/// User-facing engine settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    pub noise: NoiseProfile,
    /// Automatic level (per-device leveller + AGC2). When false, `manual_gain_db` is applied instead
    /// (the limiter and high-pass still run).
    pub auto_gain: bool,
    /// Fixed gain in dB (clamped to +-40). With `auto_gain` false it is applied after the noise stage in place of the leveller; with
    /// `auto_gain` true it is a pre-gain ahead of the whole chain (the leveller then levels the boosted signal, so a normal mic ends at
    /// the same level and a mic the leveller cannot lift fully gets the extra). 0 dB is a no-op in both modes.
    pub manual_gain_db: f32,
    /// Bypass everything except the bad-sample guard (and resampling to 48 kHz when the input rate differs).
    pub original_sound: bool,
    /// Skip all DSP while the input has been digital silence (hardware-muted mic) for over 1 s.
    pub idle_skip: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self { noise: NoiseProfile::Light, auto_gain: true, manual_gain_db: 0.0, original_sound: false, idle_skip: true }
    }
}

/// Diagnostics. Counters accumulate until [`Engine::take_stats`]; the other fields are live gauges.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    /// 10 ms frames processed (idle frames included).
    pub frames: u64,
    /// Non-finite input samples replaced by 0.
    pub bad_samples: u64,
    /// Finite input samples clamped to +-4.0.
    pub clamped: u64,
    /// Chain rebuilds after a non-finite stage output, plus dropped resampler chunks.
    pub resets: u64,
    /// Frames skipped because the mic is muted at the device.
    pub idle_frames: u64,
    /// Samples with |x| >= 0.999 on input (before the clamp): the OS/driver gain is too hot.
    pub input_clip_count: u64,
    /// Speech-gated tracked voice level at the mic input in dBFS (-120 until speech was heard).
    pub input_level_dbfs: f32,
    /// Learned per-device gain in dB (persist it per microphone).
    pub device_gain_db: f32,
    /// Latest speech probability of the noise model / leveller detector, 0..1.
    pub last_speech_prob: f32,
    /// True while the digital-silence run exceeds 1 s.
    pub muted_at_device: bool,
    /// The noise profile actually running (differs from the request when a fallback applied).
    pub effective_noise: NoiseProfile,
    /// Frames (cumulative) the Strong watchdog passed the input around the noise model because the model was deleting a voice.
    pub watchdog_frames: u64,
}

const IDLE_FRAMES: u32 = 100; // > 1 s of digital silence
/// Input is processed in slices of at most this many samples so internal queues stay bounded however much a caller pushes.
const CHUNK: usize = 4800;
const WARMUP_FRAMES: usize = 30;

struct Resamp { fft: FftFixedInOut<f32>, out: Vec<Vec<f32>> }

/// Real-time streaming engine: mono f32 samples in at any rate, 48 kHz mono f32 out.
pub struct Engine {
    settings: Settings,
    effective: NoiseProfile,
    chain: Chain,
    rate: u32,
    res: Option<Resamp>,
    rin: Vec<f32>,
    fifo: Vec<f32>,
    zero_run: u32,
    stats: Stats,
    hp: [f64; 4], // input high-pass state (x1, x2, y1, y2)
    hp_ready: bool,
    model: Option<Arc<Vec<u8>>>,
    carry_gain_db: f32,
    /// a settled/persisted device gain is in force: rebuilt chains start their AGC2 warm
    warm: bool,
    /// audio has been processed since construction
    started: bool,
    /// watchdog frames of chains that were replaced (the stat is cumulative for the engine)
    wd_base: u64,
    /// manual noise gate (None = off, the default)
    gate: Option<crate::gate::Gate>,
}

fn make_config(s: &Settings, have_model: bool) -> (Config, NoiseProfile) {
    let _ = have_model;
    let (mut cfg, eff) = match s.noise {
        NoiseProfile::Off => { let mut c = profiles::light(); c.ns.kind = NsKind::Off; (c, NoiseProfile::Off) }
        NoiseProfile::Light => (profiles::light(), NoiseProfile::Light),
        #[cfg(feature = "dfn-core")]
        NoiseProfile::Strong => if have_model { (profiles::strong(), NoiseProfile::Strong) } else { (profiles::strong_std(), NoiseProfile::StrongStd) },
        #[cfg(feature = "dfn-core")]
        NoiseProfile::StrongStd => (profiles::strong_std(), NoiseProfile::StrongStd),
        #[cfg(not(feature = "dfn-core"))]
        NoiseProfile::Strong | NoiseProfile::StrongStd => (profiles::strong_fe(), NoiseProfile::Strong),
    };
    if !s.auto_gain {
        cfg.trim.enabled = false;
        cfg.apm.agc2.adaptive = false; // fixed gain + limiter only; the manual gain is applied by the chain
    }
    (cfg, eff)
}

impl Engine {
    /// Build an engine for input at `sample_rate` Hz (8000..=384000). Warms the models up so the first live
    /// frames are not slow. Allocates; do this off the audio thread.
    pub fn new(settings: &Settings, sample_rate: u32) -> Result<Self, Error> {
        let (cfg, eff) = make_config(settings, false);
        let chain = Chain::new(&cfg, None, settings.manual_gain_db, false).map_err(Error::Init)?;
        let mut e = Self {
            settings: *settings, effective: eff, chain, rate: 48000, res: None, rin: Vec::new(), fifo: Vec::new(),
            zero_run: 0, stats: Stats::blank(eff), hp: [0.0; 4], hp_ready: false, model: None, carry_gain_db: 0.0, warm: false, started: false, wd_base: 0, gate: None,
        };
        e.set_sample_rate(sample_rate)?;
        e.warm_up();
        Ok(e)
    }

    fn warm_up(&mut self) {
        // the first inferences of a neural model allocate and are slow; do them now, not on the first live frames
        for _ in 0..WARMUP_FRAMES { let mut z = [0f32; FRAME]; self.chain.process(&mut z); }
    }

    /// Provide the DeepFilterNet 3 *low-delay* model (the tar.gz, about 36 MB; not bundled). If the current
    /// settings request `Strong` the chain is rebuilt with it now (device gain kept). Bytes are kept so later
    /// rebuilds can reuse them. Without the `dfn` feature this validates nothing and has no effect.
    pub fn set_strong_model(&mut self, bytes: Vec<u8>) -> Result<(), Error> {
        let model = Arc::new(bytes);
        if self.settings.noise == NoiseProfile::Strong {
            self.rebuild(&self.settings.clone(), Some(model.clone()))?;
        }
        self.model = Some(model);
        Ok(())
    }

    /// Replace all settings. Rebuilds the processing chain (noise model state restarts) but KEEPS the learned
    /// device gain. A change of only `original_sound` or `idle_skip` does not touch the chain.
    pub fn set_settings(&mut self, s: &Settings) -> Result<(), Error> {
        if *s == self.settings { return Ok(()); }
        let same_chain = s.noise == self.settings.noise && s.auto_gain == self.settings.auto_gain;
        // auto gain on: the mic-volume pre-gain is retargeted on the running chain (no rebuild, nothing relearned). Auto gain off: the
        // manual gain is baked in at construction, so only an unchanged value skips the rebuild.
        if same_chain && s.auto_gain { self.chain.set_pre_gain_db(s.manual_gain_db); self.settings = *s; return Ok(()); }
        if same_chain && s.manual_gain_db == self.settings.manual_gain_db { self.settings = *s; return Ok(()); }
        let m = self.model.clone();
        self.rebuild(s, m)
    }

    fn rebuild(&mut self, s: &Settings, model: Option<Arc<Vec<u8>>>) -> Result<(), Error> {
        let (cfg, eff) = make_config(s, model.is_some());
        let carry = self.device_gain_db();
        let warm = self.warm || self.chain.level_dbfs().is_some();
        // same noise profile and same model: keep the running noise stage instead of loading the model again
        let reuse = if eff == self.effective && model.as_ref().map(Arc::as_ptr) == self.model.as_ref().map(Arc::as_ptr) { self.chain.take_ns_if(&cfg.ns) } else { None };
        let reused = reuse.is_some();
        let mut chain = Chain::new_reusing(&cfg, model.as_ref().map(|m| m.as_slice()), s.manual_gain_db, warm, reuse).map_err(Error::Init)?;
        self.warm = warm;
        chain.set_device_gain_db(carry);
        self.wd_base += self.chain.watchdog_frames();
        self.chain = chain; self.settings = *s; self.effective = eff; self.carry_gain_db = carry;
        self.stats.effective_noise = eff;
        // a kept noise stage is already warm, and running 30 frames through the Strong model here cost ~200 ms of backlog
        if !reused { self.warm_up(); }
        Ok(())
    }

    /// Change the input sample rate. A rate change alone is NOT treated as a new microphone: all processing state
    /// (including the learned device gain) is kept. If the capture *device* changed, also call
    /// [`device_changed`](Self::device_changed).
    pub fn set_sample_rate(&mut self, rate: u32) -> Result<(), Error> {
        if !(8000..=384000).contains(&rate) { return Err(Error::UnsupportedSampleRate(rate)); }
        let res = if rate == 48000 { None } else {
            // Chunk size is requested in OUTPUT frames (10 ms at 48 kHz). rubato then picks the matching input chunk
            // (~10 ms of input). The rig prototype passed rate/100 here, which rubato scaled down again by the rate
            // ratio, giving a 3-4 ms FFT and a badly rolled-off passband for rates below 44.1 kHz.
            let fft = FftFixedInOut::<f32>::new(rate as usize, 48000, FRAME, 1).map_err(|e| Error::Resampler(e.to_string()))?;
            let out = fft.output_buffer_allocate(true);
            Some(Resamp { fft, out })
        };
        // Reserve once so steady-state pushes never reallocate (inputs larger than CHUNK are sliced).
        let need = res.as_ref().map(|r| r.fft.input_frames_next()).unwrap_or(0);
        let out_max = res.as_ref().map(|r| r.out.first().map(|v| v.len()).unwrap_or(0)).unwrap_or(0);
        self.rin.clear(); self.rin.reserve(CHUNK + need);
        let fifo_cap = if res.is_some() { (CHUNK / need.max(1) + 2) * out_max + 2 * FRAME } else { CHUNK + 2 * FRAME };
        self.fifo.reserve(fifo_cap);
        self.rate = rate; self.res = res;
        Ok(())
    }

    /// The capture device (microphone) changed: forget everything learned about the old one (level trackers,
    /// loud-voice reference, AGC2 state, input filter) so a hotter or quieter mic converges immediately instead of
    /// inheriting the old gain. `initial_gain_db`: a remembered gain for the NEW mic, or `None` for 0 dB. The noise
    /// model keeps its state. Even without this call the leveller self-heals after ~2 s (much quieter) / ~4 s (much
    /// hotter) of speech, but a client that knows the device changed should say so. Not called by `set_sample_rate`.
    pub fn device_changed(&mut self, initial_gain_db: Option<f32>) {
        let g = initial_gain_db.filter(|g| g.is_finite());
        // DeepFilterNet keeps recurrent state we cannot reset, so for the Strong profiles rebuild the model
        // (about a second: call this off the audio thread). On failure the old chain stays.
        if matches!(self.effective, NoiseProfile::Strong | NoiseProfile::StrongStd) {
            let (st, m) = (self.settings, self.model.clone());
            let _ = self.rebuild(&st, m);
        }
        self.warm = g.is_some();
        self.chain.reset_device(g.unwrap_or(0.0), g.is_some());
        self.carry_gain_db = g.unwrap_or(0.0).clamp(-25.0, 45.0);
        self.zero_run = 0;
        self.hp_ready = false; // re-settle the input high-pass on the new device's first sample
    }

    /// Algorithmic delay in 48 kHz samples (noise model + resampler). Output sample `i + delay` corresponds to input `i`.
    pub fn delay_samples(&self) -> usize {
        let r = self.res.as_ref().map(|r| r.fft.output_delay()).unwrap_or(0);
        if self.settings.original_sound { r } else { self.chain.delay_nominal + r }
    }

    /// Learned per-device gain in dB (0 until the leveller has heard speech, or if `auto_gain` was never on).
    pub fn device_gain_db(&self) -> f32 { self.chain.device_gain_db().unwrap_or(self.carry_gain_db) }

    /// Start from a previously learned gain (e.g. persisted for this microphone) so the first words of a call
    /// are already at level. Clamped to the leveller range; non-finite values are ignored.
    pub fn set_initial_device_gain_db(&mut self, g: f32) {
        if !g.is_finite() { return; }
        match self.chain.gain_range_db() { Some((lo, hi)) => self.carry_gain_db = g.clamp(lo, hi), None => self.carry_gain_db = g.clamp(-25.0, 45.0) }
        self.chain.set_device_gain_db(g);
        if !self.warm { self.warm = true; if !self.started { self.chain.warm_agc(); } }
    }

    /// Snapshot of the diagnostics (counters keep accumulating).
    pub fn stats(&self) -> Stats {
        let mut s = self.stats;
        s.device_gain_db = self.device_gain_db();
        s.input_level_dbfs = self.chain.level_dbfs().unwrap_or(-120.0);
        s.last_speech_prob = self.chain.last_speech_prob;
        s.muted_at_device = self.zero_run > IDLE_FRAMES;
        s.effective_noise = self.effective;
        s.watchdog_frames = self.wd_base + self.chain.watchdog_frames();
        s
    }

    /// Snapshot and reset the counters (gauges are unaffected).
    pub fn take_stats(&mut self) -> Stats {
        let s = self.stats();
        self.stats.frames = 0; self.stats.bad_samples = 0; self.stats.clamped = 0; self.stats.resets = 0; self.stats.idle_frames = 0; self.stats.input_clip_count = 0;
        s
    }

    /// Samples currently held in the internal queues (bounded: below one frame plus one resampler chunk after any push).
    pub fn queued_samples(&self) -> usize { self.rin.len() + self.fifo.len() }

    /// Feed any number of mono samples at the current rate; returns whatever 48 kHz output is ready.
    /// Allocates the result; prefer [`push_into`](Self::push_into) on a real-time thread.
    pub fn push(&mut self, x: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(x.len() * 48000 / self.rate as usize + FRAME);
        self.push_into(x, &mut out);
        out
    }

    /// Like [`push`](Self::push) but APPENDS the output to `out` (clear it first if you want only this call's
    /// output). Allocation-free in steady state once `out` has capacity for one call's output.
    pub fn push_into(&mut self, x: &[f32], out: &mut Vec<f32>) {
        for c in x.chunks(CHUNK) { self.push_chunk(c, out); }
    }

    fn push_chunk(&mut self, x: &[f32], out: &mut Vec<f32>) {
        // 1. guard: non-finite -> 0, |x| > 4 clamped, hot input counted
        {
            let dst = if self.res.is_some() { &mut self.rin } else { &mut self.fifo };
            for &v in x {
                let v = if v.is_finite() { v } else { self.stats.bad_samples += 1; 0.0 };
                if v.abs() >= 0.999 { self.stats.input_clip_count += 1; }
                let c = v.clamp(-4.0, 4.0); if c != v { self.stats.clamped += 1; }
                dst.push(c);
            }
        }
        // 2. resample to 48 kHz
        if let Some(r) = &mut self.res {
            let mut pos = 0;
            loop {
                let need = r.fft.input_frames_next();
                if self.rin.len() - pos < need { break; }
                match r.fft.process_into_buffer(&[&self.rin[pos..pos + need]], &mut r.out, None) {
                    Ok((_, n)) => self.fifo.extend_from_slice(&r.out[0][..n]),
                    Err(_) => { self.stats.resets += 1; }
                }
                pos += need;
            }
            self.rin.drain(..pos);
        }
        // 3. bypass: guard + resample only
        if self.settings.original_sound {
            out.extend(self.fifo.iter().map(|v| v.clamp(-1.0, 1.0)));
            self.fifo.clear();
            return;
        }
        // 4. frames
        let mut frame = [0f32; FRAME];
        let mut pos = 0;
        while self.fifo.len() - pos >= FRAME {
            frame.copy_from_slice(&self.fifo[pos..pos + FRAME]); pos += FRAME;
            // Start the high-pass already settled on the first sample, so a constant DC offset present from the very
            // first sample does not produce a start-up click (the rig prototype began from zero state).
            if !self.hp_ready { let x0 = frame[0] as f64; self.hp = [x0, x0, 0.0, 0.0]; self.hp_ready = true; }
            // 80 Hz 2nd-order high-pass first: removes DC offset and mains hum before anything measures level
            const B: [f64; 3] = [0.99262254, -1.98524509, 0.99262254]; const A: [f64; 2] = [-1.98519066, 0.98529951];
            for v in frame.iter_mut() { let x0 = *v as f64; let y0 = B[0] * x0 + B[1] * self.hp[0] + B[2] * self.hp[1] - A[0] * self.hp[2] - A[1] * self.hp[3]; self.hp[1] = self.hp[0]; self.hp[0] = x0; self.hp[3] = self.hp[2]; self.hp[2] = y0; *v = y0 as f32; }
            self.stats.frames += 1;
            self.started = true;
            let silent = frame.iter().all(|v| v.abs() < 1e-5);
            if silent { self.zero_run = self.zero_run.saturating_add(1); } else { self.zero_run = 0; }
            if self.settings.idle_skip && self.zero_run > IDLE_FRAMES {
                // mic is muted at the device (pure digital silence for > 1 s): keep all state, do no work
                self.stats.idle_frames += 1; out.extend_from_slice(&[0f32; FRAME]);
                if crate::testing::tracing() { crate::testing::trace_push(crate::testing::FrameTrace { applied_db: f32::NAN, learned_db: f32::NAN, ..Default::default() }); }
                continue;
            }
            if let Some(g) = &mut self.gate { g.detect(crate::rms_dbfs(&frame)); }
            let ok = self.chain.process(&mut frame);
            if !ok || frame.iter().any(|v| !v.is_finite()) {
                // a stage produced garbage: never pass it on; rebuild the chain (keeping the device gain) and carry on
                self.stats.resets += 1;
                self.recover();
                frame = [0f32; FRAME];
            }
            if let Some(g) = &mut self.gate { g.apply(&mut frame); }
            for v in frame.iter_mut() { *v = v.clamp(-1.0, 1.0); }
            out.extend_from_slice(&frame);
        }
        self.fifo.drain(..pos);
    }

    /// Manual noise gate: `Some(threshold)` silences the output while the microphone level (dBFS, RMS per 10 ms,
    /// measured before any processing) stays below the threshold; `None` turns it off (the default). The threshold is
    /// fixed: nothing adapts it. Clamped to -100..0 dBFS; a non-finite value turns the gate off. Not applied in
    /// `original_sound`. Cheap: safe to call from the audio thread.
    pub fn set_gate_threshold_dbfs(&mut self, threshold: Option<f32>) {
        match threshold.filter(|t| t.is_finite()) {
            None => self.gate = None,
            Some(t) => match &mut self.gate { Some(g) => g.set_threshold(t), None => self.gate = Some(crate::gate::Gate::new(t)) },
        }
    }
    /// The manual gate's threshold, if it is on.
    pub fn gate_threshold_dbfs(&self) -> Option<f32> { self.gate.as_ref().map(|g| g.threshold()) }
    /// False while the manual gate is holding the output silent. True when the gate is off.
    pub fn gate_open(&self) -> bool { self.gate.as_ref().map_or(true, |g| g.is_open()) }

    fn recover(&mut self) {
        let (cfg, _) = make_config(&self.settings, self.model.is_some());
        let carry = self.device_gain_db();
        let carry = if carry.is_finite() { carry } else { 0.0 };
        let m = self.model.clone();
        let warm = self.warm || self.chain.level_dbfs().is_some();
        if let Ok(mut c) = Chain::new(&cfg, m.as_ref().map(|m| m.as_slice()), self.settings.manual_gain_db, warm) { c.set_device_gain_db(carry); self.wd_base += self.chain.watchdog_frames(); self.chain = c; }
    }
}

impl Stats {
    fn blank(eff: NoiseProfile) -> Self {
        Self { frames: 0, bad_samples: 0, clamped: 0, resets: 0, idle_frames: 0, input_clip_count: 0, input_level_dbfs: -120.0, device_gain_db: 0.0, last_speech_prob: 0.0, muted_at_device: false, effective_noise: eff, watchdog_frames: 0 }
    }
}
