//! One 10 ms frame through the whole pipeline (48 kHz mono):
//! `[leveller (pre)] -> noise model -> [loud-voice guard] -> [leveller (post) | manual gain] -> AGC2/limiter/HPF`.
use crate::apm::Apm;
use crate::config::*;
use crate::ns::{Guard, NsStage, Rnnoise};
#[cfg(feature = "dfn-core")]
use crate::ns::Dfn3;
use crate::trim::Trim;
use crate::vad::SpeechDetector;
use crate::watchdog::{Obs, Watchdog};
use crate::{rms_dbfs, FRAME};

pub(crate) struct Chain {
    manual: f32,
    /// Auto gain only: the user's mic-volume slider as a gain AHEAD of everything (VAD, leveller, noise model), as if the mic itself
    /// were hotter. 1.0 = off (the frame is not touched at all). `pre_now` ramps to `pre` over one frame so a slider move does not click.
    pre: f32,
    pre_now: f32,
    trim: Option<Trim>,
    ns: Option<Box<dyn NsStage>>,
    guard: Option<Guard>,
    /// Strong only (standalone model + leveller before it): never let the model delete a voice, see watchdog.rs
    wd: Option<Watchdog>,
    pre_fb: bool,
    apm: Apm,
    cfg: Config,
    base_agc_initial: f32,
    pub delay_nominal: usize,
    pub last_speech_prob: f32,
    pause: PauseCut,
    comp: Comp,
    det: Option<SpeechDetector>,
    talk: Talking,
    confirm: Option<Confirm>,
    vcap: Option<VoiceCap>,
}

// ---- Pause mute -------------------------------------------------------------------------------------------------
// While a noise profile is on, the output is SILENT whenever the talker is not speaking, as it is on Discord (the
// reference take, 2026-11-21: 18 % of Discord's 10 ms frames are digital silence, the shortest silent run one frame).
// What opens it is the level of the DENOISED voice at the microphone, measured against the talker's own normal level:
// anything within PAUSE_BELOW_TALKER_DB of it is their voice (looking away from the mic included), anything further
// down is the room. The noise model's speech probability only has to be non-negligible. The normal level rises
// quickly with confident speech and falls very slowly, so a quiet stretch does not lower the bar.
/// A sound this far under the talker's normal level does not open the mute (dB).
pub(crate) const PAUSE_BELOW_TALKER_DB: f32 = 32.75;
/// ...and never anything under this at the mic (dBFS), whatever the talker's level.
const PAUSE_ABS_FLOOR_DBFS: f32 = -90.0;
/// Stay open this long after the last frame that qualified (word tails, the gaps inside a sentence).
const PAUSE_HOLD_FRAMES: u32 = 17;
const PAUSE_ATTACK_MS: f32 = 1.0;
const PAUSE_RELEASE_MS: f32 = 60.0;
/// The talker's normal level: frames this confidently speech move it, up in REF_UP_S, down in REF_DOWN_S.
const PAUSE_REF_PROB: f32 = 0.8;
const PAUSE_REF_UP_S: f32 = 0.5;
const PAUSE_REF_DOWN_S: f32 = 30.0;
/// The limiter's ceiling is 0 dBFS; every sample is trimmed by this much whenever auto gain is on (a fixed part of the
/// level calibration against the reference take: do not move it to move the ceiling, use `OUT_CEILING_DB`).
pub(crate) const OUT_TRIM_DB: f32 = -1.0;
/// Nothing leaves the chain louder than this (peak, dBFS), whatever the talker does. A shout is held by the compressor
/// (frame level) and by this shaper (peaks); speech at normal levels never gets near it and passes untouched.
/// -9 dBFS (was -6, and -1 before the 2026-11-22 sweep): the owner heard everyone as too loud (2026-11-23) and asked for the
/// loud bursts to sit lower; the 0.8 knee leaves everything under -10.9 dBFS untouched, which is the loud end of normal speech
/// at the new level (normal speech peaks sit around -14 dBFS).
pub(crate) const OUT_CEILING_DB: f32 = -9.0;
/// Below this share of the ceiling (linear) a sample passes unchanged; above it a tanh shoulder approaches the ceiling and never reaches it.
const CEIL_KNEE: f32 = 0.8;
/// Soft peak ceiling, memoryless (no delay, no gain steps, bounded by construction).
pub(crate) fn limit_peaks(frame: &mut [f32], ceiling_db: f32) {
    let c = 10f32.powf(ceiling_db / 20.0);
    if c >= 10f32.powf(OUT_TRIM_DB / 20.0) { return; } // the fixed trim already keeps peaks under it
    let (k, w) = (c * CEIL_KNEE, c * (1.0 - CEIL_KNEE));
    for s in frame.iter_mut() {
        let a = s.abs();
        if a > k { *s = s.signum() * (k + w * ((a - k) / w).tanh()).min(c); }
    }
}

// ---- Compressor ---------------------------------------------------------------------------------------------------
// Loud bursts the auto gain has not caught yet (a shout, a laugh, the first frames of a lean-in) are held, not left to the
// gain alone: above COMP_THRESHOLD_DBFS (10 ms frame level, after the auto gain) the excess is divided by COMP_RATIO, at
// once, and let go within a frame or two. Was -9, then -10 (2026-11-22); -13 with the auto gain's target lowered by about
// 3 dB (2026-11-23, owner: "everyone is too loud"), so a loud burst sits 3 dB lower than it did. The auto gain itself now
// turns a louder voice down (it did not before), so this is the catch for what it is too slow for, not the main control.
pub(crate) const COMP_THRESHOLD_DBFS: f32 = -13.0;
pub(crate) const COMP_RATIO: f32 = 5.2;
const COMP_RELEASE_S: f32 = 0.01;

// ---- Nothing louder than the talker's own voice ----------------------------------------------------------------------
// A crisp bag or a crunch right at the microphone can be 15-20 dB louder than the person (2026-11-21 eating take: +17.5 dB
// at the mic; Discord sends it at +5.6 dB). Whatever the noise model leaves of such a sound is held to the talker's own
// speech level plus a margin. The level is learned only from frames the speech detector is sure about (VCAP_SURE), rises
// within VCAP_RISE_S (so raising your voice is not held for long) and falls very slowly. Only frames the detector does NOT
// take for speech (probability below the gate) are held: an ungated cap lowered the score of the loud-eating take.
const VCAP_SURE: f32 = 0.9;
const VCAP_RISE_S: f32 = 0.5;
const VCAP_FALL_S: f32 = 30.0;
const VCAP_RELEASE_S: f32 = 0.05;
/// frames quieter than this (dBFS) never teach the level
const VCAP_FLOOR_DBFS: f32 = -70.0;

struct VoiceCap { level: Option<f32>, g: f32, margin: f32, gate: f32, a_up: f32, a_down: f32, a_rel: f32 }
impl VoiceCap {
    fn new(c: &VoiceCapCfg) -> Self {
        let a = |sec: f32| 1.0 - (-(FRAME as f32 / 48000.0) / sec).exp();
        Self { level: None, g: 0.0, margin: c.margin_db, gate: c.max_speech_prob, a_up: a(VCAP_RISE_S), a_down: a(VCAP_FALL_S), a_rel: a(VCAP_RELEASE_S) }
    }
    fn reset(&mut self) { self.level = None; self.g = 0.0; }
    /// `level_dbfs`: level of the (denoised) frame, `detector_prob`: the speech detector's latest probability
    fn apply(&mut self, frame: &mut [f32; FRAME], level_dbfs: f32, detector_prob: f32) {
        if detector_prob >= VCAP_SURE && level_dbfs > VCAP_FLOOR_DBFS {
            self.level = Some(match self.level { None => level_dbfs, Some(r) => r + (if level_dbfs > r { self.a_up } else { self.a_down }) * (level_dbfs - r) });
        }
        let want = match self.level { Some(r) if detector_prob < self.gate => -(level_dbfs - (r + self.margin)).max(0.0), _ => 0.0 };
        let g0 = self.g;
        self.g = if want < self.g { want } else { self.g + (want - self.g) * self.a_rel };
        if g0 == 0.0 && self.g == 0.0 { return; }
        let (a, b) = (10f32.powf(g0 / 20.0), 10f32.powf(self.g / 20.0));
        for (i, s) in frame.iter_mut().enumerate() { let t = (i + 1) as f32 / FRAME as f32; *s *= a + (b - a) * t; }
    }
}

pub(crate) struct Comp { a_rel: f32, g: f32, thr: f32, ratio: f32 }
impl Comp {
    fn new() -> Self { Self { a_rel: 1.0 - (-(FRAME as f32 / 48000.0) / COMP_RELEASE_S).exp(), g: 0.0, thr: COMP_THRESHOLD_DBFS, ratio: COMP_RATIO } }
    fn apply(&mut self, frame: &mut [f32; FRAME]) {
        let over = (rms_dbfs(frame) - self.thr).max(0.0);
        let want = -over * (1.0 - 1.0 / self.ratio);
        let g0 = self.g;
        self.g = if want < self.g { want } else { self.g + (want - self.g) * self.a_rel };
        if g0 == 0.0 && self.g == 0.0 { return; }
        let (a, b) = (10f32.powf(g0 / 20.0), 10f32.powf(self.g / 20.0));
        for (i, s) in frame.iter_mut().enumerate() { let t = (i + 1) as f32 / FRAME as f32; *s *= a + (b - a) * t; }
    }
}

// ---- Is a person talking? -------------------------------------------------------------------------------------------
// The speech detector (vad.rs) answers every 32 ms. This turns its probability into a yes/no with a little memory.
/// Talking starts above TALK_ON, lasts while the probability stays above TALK_OFF and for TALK_HOLD_WINDOWS (32 ms each)
/// after. Low on purpose: the detector is slow to commit at the start of a word (about 40-55 ms on the reference takes),
/// and what it has to tell apart is a voice from a bag of crisps (0.02-0.1 on the 2026-11-21 eating take), not from silence.
const TALK_ON: f32 = 0.15;
const TALK_OFF: f32 = 0.08;
const TALK_HOLD_WINDOWS: u32 = 6;

struct Talking { on: bool, hold: u32, p_on: f32, p_off: f32, hold_windows: u32 }
impl Talking {
    fn new() -> Self { Self { on: false, hold: 0, p_on: TALK_ON, p_off: TALK_OFF, hold_windows: TALK_HOLD_WINDOWS } }
    fn window(&mut self, p: f32) {
        if p > self.p_on { self.on = true; self.hold = self.hold_windows; }
        else if self.on && p > self.p_off { self.hold = self.hold_windows; }
        else if self.on { if self.hold > 0 { self.hold -= 1; } else { self.on = false; } }
    }
    fn reset(&mut self) { self.on = false; self.hold = 0; }
}

// ---- Strong: only a voice stays on the air ----------------------------------------------------------------------------
// The pause mute opens the instant something voice-like arrives (no delay, no clipped word starts). In Strong it then
// has `prov_frames` to be confirmed by the speech detector. A sound that is not confirmed is cut off, and from then on
// nothing opens the mute except confirmed speech: a bag of crisps gets one short blip, not ten seconds on the air.
/// An unconfirmed sound may stay on the air this long (10 ms frames)...
const CONFIRM_FRAMES: u32 = 12;
/// ...and after this much quiet the next sound is given the benefit of the doubt again.
const CONFIRM_REGAIN_FRAMES: u32 = 40;

struct Confirm { trust: bool, prov: u32, quiet: u32, prov_frames: u32, regain_frames: u32 }
impl Confirm {
    fn new() -> Self { Self { trust: true, prov: 0, quiet: 0, prov_frames: CONFIRM_FRAMES, regain_frames: CONFIRM_REGAIN_FRAMES } }
    fn allow(&mut self, fast_open: bool, talking: bool) -> bool {
        if talking { self.trust = true; self.prov = 0; self.quiet = 0; return fast_open; }
        if !fast_open {
            self.quiet += 1;
            if self.prov > 0 { self.trust = false; self.prov = 0; }
            if !self.trust && self.regain_frames > 0 && self.quiet >= self.regain_frames { self.trust = true; }
            return false;
        }
        self.quiet = 0;
        if !self.trust { return false; }
        self.prov += 1;
        if self.prov > self.prov_frames { self.trust = false; self.prov = 0; return false; }
        true
    }
    fn reset(&mut self) { self.trust = true; self.prov = 0; self.quiet = 0; }
}

struct PauseCut { gain: f32, hold: u32, k_up: f32, k_down: f32, talker: Option<f32>, a_up: f32, a_down: f32, below: f32, min_prob: f32, hold_frames: u32, ref_prob: f32 }
impl PauseCut {
    fn new(min_prob: f32) -> Self {
        let k = |ms: f32| 1.0 - (-1.0 / (ms * 0.001 * 48000.0)).exp();
        let a = |s: f32| 1.0 - (-(FRAME as f32 / 48000.0) / s).exp();
        // starts open: the first word of a call must not be swallowed
        Self { gain: 1.0, hold: PAUSE_HOLD_FRAMES, k_up: k(PAUSE_ATTACK_MS), k_down: k(PAUSE_RELEASE_MS), talker: None, a_up: a(PAUSE_REF_UP_S), a_down: a(PAUSE_REF_DOWN_S),
            below: PAUSE_BELOW_TALKER_DB, min_prob, hold_frames: PAUSE_HOLD_FRAMES, ref_prob: PAUSE_REF_PROB }
    }
    /// `voice_dbfs`: level of the denoised voice at the mic for this frame, `p`: speech probability, `force`: the loud-voice guard is protecting this frame
    fn decide(&mut self, voice_dbfs: f32, p: f32, force: bool, talking: bool) -> bool {
        if talking && p >= self.ref_prob && voice_dbfs > -80.0 {
            self.talker = Some(match self.talker { None => voice_dbfs, Some(r) => r + (if voice_dbfs > r { self.a_up } else { self.a_down }) * (voice_dbfs - r) });
        }
        let near_talker = match self.talker { Some(r) => voice_dbfs >= r - self.below, None => true };
        force || (p >= self.min_prob && voice_dbfs >= PAUSE_ABS_FLOOR_DBFS && near_talker)
    }
    fn reset(&mut self) { self.talker = None; self.hold = self.hold_frames; }
    fn apply(&mut self, frame: &mut [f32; FRAME], speech: bool) {
        if speech { self.hold = self.hold_frames; } else if self.hold > 0 { self.hold -= 1; }
        let target = if self.hold > 0 { 1.0 } else { 0.0 };
        if self.gain == target && target == 1.0 { return; }
        let k = if target > self.gain { self.k_up } else { self.k_down };
        for s in frame.iter_mut() { self.gain += (target - self.gain) * k; *s *= self.gain; }
        if (self.gain - target).abs() < 1e-4 { self.gain = target; }
    }
}

/// AGC2 starts every call at `initial_gain_db` (10 dB in the profiles) and walks down from there at 6 dB/s. That is
/// right for a cold start but makes a call that starts from a persisted device gain (already settled) 6-9 dB too loud
/// for its first second. When a gain is restored the AGC2 starts here instead, roughly where it settles once the
/// leveller has normalised the level (about 0-3 dB on synthetic speech; an undershoot is preferred to an overshoot).
pub(crate) const WARM_AGC2_INITIAL_GAIN_DB: f32 = 1.0;

/// RNNoise (nnnoiseless 0.5.2) algorithmic delay measured with an impulse test.
const RNNOISE_DELAY_SAMPLES: usize = 480;

/// dB -> linear gain, clamped to the engine's +-40 dB; 0 dB (and anything non-finite) is exactly 1.0.
fn db_to_gain(db: f32) -> f32 { if !db.is_finite() || db == 0.0 { 1.0 } else { 10f32.powf(db.clamp(-40.0, 40.0) / 20.0) } }

impl Chain {
    /// `model`: DFN3 model tar.gz bytes for the Strong profile (None = bundled standard model).
    /// `manual_gain_db`: fixed gain used instead of the leveller when `cfg.trim.enabled` is false.
    pub fn new(cfg: &Config, model: Option<&[u8]>, manual_gain_db: f32, warm: bool) -> Result<Self, String> { Self::new_reusing(cfg, model, manual_gain_db, warm, None) }

    /// Change the pre-leveller mic gain on a running chain (auto gain on): no rebuild, no state lost. Ignored when auto gain is off
    /// (that chain applies its manual gain after the noise stage and is rebuilt for it).
    pub fn set_pre_gain_db(&mut self, db: f32) { if self.trim.is_some() { self.pre = db_to_gain(db); } }

    /// The noise stage of this chain, if its configuration is exactly `ns` (so another chain can take it over).
    pub fn take_ns_if(&mut self, ns: &Ns) -> Option<Box<dyn NsStage>> { if self.cfg.ns == *ns { self.ns.take() } else { None } }

    /// As [`new`](Self::new), but with a noise stage taken from the chain being replaced (`take_ns_if`). Loading the
    /// Strong model takes about a second on a free core and several on a busy one; a change that does not touch the
    /// noise profile (auto gain on/off, a manual gain) must not pay that (call report 538ab36e, 2026-11-21: toggling
    /// auto gain under native Strong outlasted the page's 5 s settings timeout and the call fell back to Light).
    pub fn new_reusing(cfg: &Config, model: Option<&[u8]>, manual_gain_db: f32, warm: bool, reuse: Option<Box<dyn NsStage>>) -> Result<Self, String> {
        if !(0.0..=1.0).contains(&cfg.ns.mix) { return Err("ns.mix must be in 0..1".into()); }
        let _ = model;
        let ns: Option<Box<dyn NsStage>> = if reuse.is_some() { reuse } else { match cfg.ns.kind {
            NsKind::Rnnoise => Some(Box::new(Rnnoise::new(&cfg.ns))),
            #[cfg(feature = "dfn-core")]
            NsKind::Dfn3 => Some(Box::new(Dfn3::new(&cfg.ns, model)?)),
            #[cfg(not(feature = "dfn-core"))]
            NsKind::Dfn3 => return Err("DeepFilterNet needs the `dfn` feature".into()),
            NsKind::FastEnh => Some(Box::new(crate::ns_fastenh::FastEnh::new(&cfg.ns)?)),
            NsKind::Off => None,
        } };
        let delay = ns.as_ref().map(|n| n.delay_samples()).unwrap_or(0) + if cfg.ns.kind == NsKind::Rnnoise { RNNOISE_DELAY_SAMPLES } else { 0 };
        let manual = if cfg.trim.enabled || !manual_gain_db.is_finite() { 1.0 } else { 10f32.powf(manual_gain_db.clamp(-40.0, 40.0) / 20.0) };
        let pre = if cfg.trim.enabled { db_to_gain(manual_gain_db) } else { 1.0 };
        let mut cfg = cfg.clone();
        let base_agc_initial = cfg.apm.agc2.initial_gain_db;
        if warm { cfg.apm.agc2.initial_gain_db = WARM_AGC2_INITIAL_GAIN_DB; }
        Ok(Self {
            manual, pre, pre_now: pre,
            trim: if cfg.trim.enabled { Some(Trim::new(&cfg.trim)) } else { None },
            guard: if cfg.ns.guard_margin_db > 0.0 && ns.is_some() { Some(Guard::new(&cfg.ns)) } else { None },
            wd: if cfg.ns.kind == NsKind::Dfn3 && cfg.trim.enabled && cfg.trim.pre && cfg.ns.guard_margin_db > 0.0 { Some(Watchdog::new()) } else { None },
            pre_fb: cfg.trim.pre,
            det: if cfg.ns.kind != NsKind::Off { Some(SpeechDetector::new()) } else { None }, talk: Talking::new(), confirm: if cfg.ns.confirm_speech { Some(Confirm::new()) } else { None }, vcap: cfg.ns.voice_cap.as_ref().map(VoiceCap::new),
            pause: PauseCut::new(cfg.ns.pause_min_prob),
            ns, apm: Apm::new(&cfg), cfg, base_agc_initial, delay_nominal: delay, last_speech_prob: 0.0, comp: Comp::new(),
        })
    }

    /// Restart only the AGC2 with the warm initial gain (used when a persisted device gain is restored before any audio).
    pub fn warm_agc(&mut self) {
        self.cfg.apm.agc2.initial_gain_db = WARM_AGC2_INITIAL_GAIN_DB;
        self.apm = Apm::new(&self.cfg);
        for _ in 0..30 { let mut z = [0f32; FRAME]; self.apm.process(&mut z); }
    }

    /// The capture device changed: relearn everything about the mic. `warm`: start AGC2 at the settled gain
    /// (used when a remembered gain for the new mic is supplied).
    pub fn reset_device(&mut self, initial_db: f32, warm: bool) {
        if let Some(t) = &mut self.trim { t.reset_device(initial_db); }
        if let Some(g) = &mut self.guard { g.reset(); }
        self.pause.reset(); self.talk.reset();
        if let Some(d) = &mut self.det { d.reset(); }
        if let Some(c) = &mut self.confirm { c.reset(); }
        if let Some(v) = &mut self.vcap { v.reset(); }
        if let Some(w) = &mut self.wd { w.reset(); }
        if let Some(n) = &mut self.ns { n.reset(); }
        // the gain control learned the old mic too: start it fresh so a hotter mic cannot arrive with the old gain
        self.cfg.apm.agc2.initial_gain_db = if warm { WARM_AGC2_INITIAL_GAIN_DB } else { self.base_agc_initial };
        self.apm = Apm::new(&self.cfg);
        for _ in 0..30 { let mut z = [0f32; FRAME]; self.apm.process(&mut z); }
    }

    pub fn device_gain_db(&self) -> Option<f32> { self.trim.as_ref().map(|t| t.gain_db()) }
    pub fn gain_range_db(&self) -> Option<(f32, f32)> { self.trim.as_ref().map(|t| t.range_db()) }
    pub fn set_device_gain_db(&mut self, g: f32) { if let Some(t) = &mut self.trim { t.set_gain_db(g); } }
    /// frames spent with the model bypassed by the watchdog (cumulative for this chain)
    pub fn watchdog_frames(&self) -> u64 { self.wd.as_ref().map(|w| w.frames).unwrap_or(0) }
    pub fn level_dbfs(&self) -> Option<f32> { self.trim.as_ref().and_then(|t| t.level_dbfs()) }

    /// Process one frame in place. Returns false if the AGC stage rejected the frame (the engine counts it).
    pub fn process(&mut self, frame: &mut [f32; FRAME]) -> bool {
        // the mic-volume slider with auto gain on: a hotter mic, ahead of everything else. At 0 dB (pre == pre_now == 1.0) this is skipped
        // entirely, so the default path is bit-identical to a chain without it. Clipped at full scale like a real hotter mic would.
        if self.pre != 1.0 || self.pre_now != 1.0 {
            let (from, to) = (self.pre_now, self.pre);
            for (i, s) in frame.iter_mut().enumerate() { let g = from + (to - from) * ((i + 1) as f32 / FRAME as f32); *s = (*s * g).clamp(-1.0, 1.0); }
            self.pre_now = to;
        }
        // With a standalone noise model the leveller measures the denoised voice; without one it runs first with its own detector.
        let post = self.ns.is_some() && self.trim.is_some();
        let pre_fb = post && self.pre_fb;
        // the detector hears the microphone itself, one frame ahead of the noise model's output
        if let Some(d) = &mut self.det { if d.push(frame) { self.talk.window(d.prob); } }
        let talking = self.det.is_none() || self.talk.on || crate::testing::assumed();
        if let Some(t) = &mut self.trim { t.set_talking(talking); }
        if pre_fb { if let Some(t) = &mut self.trim { t.apply_pre(frame); } }
        if !post { if let Some(t) = &mut self.trim { t.process(frame); self.last_speech_prob = t.last_vad; } }
        if let Some(n) = &mut self.ns { n.process(frame); }
        let mut guard_m = 0.0;
        if let (Some(g), Some(n)) = (&mut self.guard, &self.ns) {
            let (w, p) = n.side(); g.apply(frame, n.dry(), w, p); guard_m = g.last;
            if let Some(wd) = &mut self.wd {
                let (dd, ww) = (rms_dbfs(n.dry()), rms_dbfs(w));
                wd.apply(frame, n.dry(), &Obs { d: dd, w: ww, per: g.last_per, vad_in: n.dry_vad(), reference: g.reference_db() });
                guard_m = guard_m.max(wd.mix());
            }
        }
        if post {
            if let (Some(t), Some(n)) = (&mut self.trim, &self.ns) {
                let (w, p) = n.side();
                let p = if talking { p } else { 0.0 }; // the auto gain learns from a voice, never from a crunch or a click
                let cut = rms_dbfs(n.dry()) - rms_dbfs(w);
                if pre_fb {
                    if guard_m > 0.5 { let f = *frame; t.update_pre(&f, p.max(0.95), 0.0); } else { t.update_pre(w, p, cut); }
                } else if guard_m > 0.5 { let f = *frame; t.process_with(frame, &f, p.max(0.95)); } else { t.process_cut(frame, w, p, cut); }
                self.last_speech_prob = n.side().1;
            }
        } else if self.trim.is_none() {
            if let Some(n) = &self.ns { self.last_speech_prob = n.side().1; }
            if self.manual != 1.0 { for s in frame.iter_mut() { *s *= self.manual; } }
        }
        if let (Some(v), Some(n), Some(d)) = (&mut self.vcap, &self.ns, &self.det) { v.apply(frame, rms_dbfs(n.side().0), d.prob); }
        if self.trim.is_some() { self.comp.apply(frame); }
        let ok = self.apm.process(frame);
        if let Some(n) = &self.ns {
            let mut open = self.pause.decide(rms_dbfs(n.side().0), self.last_speech_prob, guard_m > 0.5, talking);
            if let Some(c) = &mut self.confirm { open = c.allow(open, talking); }
            self.pause.apply(frame, open);
        }
        // with auto gain only: a manual gain is the user's own number and is applied exactly
        if self.trim.is_some() {
            let c = 10f32.powf(OUT_TRIM_DB / 20.0);
            for s in frame.iter_mut() { *s *= c; }
            limit_peaks(frame, OUT_CEILING_DB);
        }
        if crate::testing::tracing() {
            crate::testing::trace_push(crate::testing::FrameTrace {
                applied_db: self.trim.as_ref().map_or(0.0, |t| t.applied_db()), learned_db: self.trim.as_ref().map_or(0.0, |t| t.gain_db()),
                talking, prob: self.det.as_ref().map_or(0.0, |d| d.prob), comp_db: self.comp.g, pause: self.pause.gain,
                level_dbfs: self.trim.as_ref().and_then(|t| t.level_dbfs()).unwrap_or(f32::NAN), floor_dbfs: self.trim.as_ref().and_then(|t| t.noise_floor_dbfs()).unwrap_or(f32::NAN),
                cap_db: self.trim.as_ref().map_or(f32::INFINITY, |t| t.noise_cap_db()), side_prob: self.last_speech_prob,
            });
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(f: &[f32]) -> f32 { (f.iter().map(|v| v * v).sum::<f32>() / f.len() as f32).sqrt() }

    #[test]
    fn pause_mute_goes_silent_after_the_hold_and_reopens_at_once() {
        let mut p = PauseCut::new(0.03);
        for i in 0..(10 + PAUSE_HOLD_FRAMES - 1) { let mut f = [0.1f32; FRAME]; p.apply(&mut f, i < 10); assert_eq!(f[FRAME - 1], 0.1); }
        let mut f = [0.1f32; FRAME];
        for _ in 0..100 { f = [0.1f32; FRAME]; p.apply(&mut f, false); }
        assert_eq!(rms(&f), 0.0, "a pause must be digital silence");
        let mut f = [0.1f32; FRAME]; p.apply(&mut f, true);
        assert!(f[FRAME / 2] > 0.099, "reopened to {} by mid-frame", f[FRAME / 2]);
    }

    #[test]
    fn what_opens_the_mute_is_a_voice_near_the_talkers_own_level() {
        let mut p = PauseCut::new(0.03);
        assert!(p.decide(-40.0, 0.5, false, true)); // nothing known yet: any plausible sound
        for _ in 0..300 { p.decide(-25.0, 0.95, false, true); } // 3 s of the talker at -25
        assert!(p.decide(-25.0, 0.9, false, true));
        assert!(p.decide(-25.0 - PAUSE_BELOW_TALKER_DB + 3.0, 0.1, false, true), "looking away: still their voice");
        assert!(!p.decide(-25.0 - PAUSE_BELOW_TALKER_DB - 3.0, 0.9, false, true), "far under the talker: the room");
        assert!(!p.decide(-25.0, 0.0, false, true), "no speech probability at all");
        assert!(p.decide(-90.0, 0.0, true, true), "the loud-voice guard overrides");
        // ten seconds of something far quieter barely lowers the bar
        for _ in 0..1000 { p.decide(-25.0 - PAUSE_BELOW_TALKER_DB - 3.0, 0.9, false, true); }
        assert!(!p.decide(-25.0 - PAUSE_BELOW_TALKER_DB - 12.0, 0.9, false, true));
    }

    fn cap(margin: f32, gate: f32) -> VoiceCap { VoiceCap::new(&VoiceCapCfg { margin_db: margin, max_speech_prob: gate }) }
    fn tone(db: f32) -> [f32; FRAME] { let a = 10f32.powf(db / 20.0) * 2f32.sqrt(); let mut f = [0f32; FRAME]; for (i, s) in f.iter_mut().enumerate() { *s = a * (6.283_185 * 300.0 * i as f32 / 48000.0).sin(); } f }
    fn learn(c: &mut VoiceCap, db: f32, frames: usize) { for _ in 0..frames { let mut f = tone(db); c.apply(&mut f, db, 0.95); } }

    #[test]
    fn voice_cap_does_nothing_before_a_level_is_learned() {
        let mut c = cap(6.0, 0.35);
        for db in [-60.0, -30.0, -5.0] { let mut f = tone(db); let b = f; c.apply(&mut f, db, 0.1); assert_eq!(f, b, "{db} dB before any speech was heard"); }
        // frames that are not confidently speech (or are under the floor) teach nothing
        for _ in 0..50 { let mut f = tone(-20.0); c.apply(&mut f, -20.0, 0.5); }
        let mut f = tone(-5.0); let b = f; c.apply(&mut f, -5.0, 0.1); assert_eq!(f, b);
        let mut f = tone(-80.0); c.apply(&mut f, -80.0, 0.99); assert!(c.level.is_none(), "below the floor");
    }

    #[test]
    fn voice_cap_holds_a_non_speech_frame_to_the_talkers_level_plus_the_margin() {
        let mut c = cap(6.0, 0.35);
        learn(&mut c, -30.0, 100);
        let mut f = tone(-15.0); c.apply(&mut f, -15.0, 0.1);
        let out = rms_dbfs(&f);
        // the gain lands within a frame, so look at the next frame of the same sound
        let mut f = tone(-15.0); c.apply(&mut f, -15.0, 0.1);
        let out2 = rms_dbfs(&f);
        assert!((out2 - -24.0).abs() < 0.2, "15 dB over the level came out at {out2} (first frame {out}), wanted level + margin = -24");
        let mut f = tone(-28.0); let b = f; c.apply(&mut f, -28.0, 0.1); // under the cap: only the release of the previous hold is seen
        assert!(rms_dbfs(&f) <= rms_dbfs(&b) + 0.01);
    }

    #[test]
    fn voice_cap_leaves_a_frame_the_detector_takes_for_speech_alone() {
        let mut c = cap(0.0, 0.35);
        learn(&mut c, -30.0, 100);
        for p in [0.35, 0.5, 0.89] { let mut f = tone(-15.0); let b = f; c.apply(&mut f, -15.0, p); assert_eq!(f, b, "probability {p} is at or above the gate"); }
        for _ in 0..2 { let mut f = tone(-15.0); c.apply(&mut f, -15.0, 0.34); if rms_dbfs(&f) < -29.5 { return; } }
        panic!("the same frame below the gate was not held to the level");
    }

    #[test]
    fn voice_cap_level_rises_with_louder_confident_speech_and_the_cap_releases() {
        let mut c = cap(0.0, 0.35);
        learn(&mut c, -30.0, 100);
        learn(&mut c, -20.0, 100); // one second of louder speech
        let lvl = c.level.unwrap_or(-120.0);
        assert!(lvl > -22.0, "level only rose to {lvl} after a second");
        // and it does not fall quickly: five quiet seconds barely move it
        learn(&mut c, -50.0, 500);
        assert!(c.level.unwrap_or(-120.0) > lvl - 8.0);
        // release: after a hold, a quiet frame gets its gain back within a few frames
        let mut f = tone(0.0); c.apply(&mut f, 0.0, 0.1);
        for _ in 0..60 { let mut f = tone(-45.0); c.apply(&mut f, -45.0, 0.1); }
        let mut f = tone(-45.0); c.apply(&mut f, -45.0, 0.1);
        assert!((rms_dbfs(&f) - -45.0).abs() < 0.05, "still held: {}", rms_dbfs(&f));
    }

    #[test]
    fn compressor_holds_loud_frames_and_leaves_normal_ones_alone() {
        let mut c = Comp::new();
        let mk = |db: f32| { let a = 10f32.powf(db / 20.0) * 2f32.sqrt(); let mut f = [0f32; FRAME]; for (i, s) in f.iter_mut().enumerate() { *s = a * (6.283_185 * 300.0 * i as f32 / 48000.0).sin(); } f };
        let mut f = mk(COMP_THRESHOLD_DBFS - 6.0); let before = f; c.apply(&mut f); assert_eq!(f, before);
        let mut out = 0.0; for _ in 0..5 { let mut f = mk(COMP_THRESHOLD_DBFS + 9.0); c.apply(&mut f); out = rms_dbfs(&f); }
        let want = COMP_THRESHOLD_DBFS + 9.0 / COMP_RATIO;
        assert!((out - want).abs() < 0.3, "loud frame left at {out}, wanted {want}");
        for _ in 0..10 { let mut f = mk(COMP_THRESHOLD_DBFS - 6.0); c.apply(&mut f); out = rms_dbfs(&f); }
        assert!((out - (COMP_THRESHOLD_DBFS - 6.0)).abs() < 0.1, "released: {out}");
    }

    #[test]
    fn output_never_exceeds_the_ceiling() {
        let ceiling = 10f32.powf(OUT_CEILING_DB.min(OUT_TRIM_DB) / 20.0);
        for kind in [NsKind::Rnnoise, NsKind::Off] {
            let mut cfg = crate::profiles::light(); cfg.ns.kind = kind;
            let mut c = Chain::new(&cfg, None, 0.0, false).unwrap();
            let mut peak = 0f32;
            for i in 0..600 {
                let mut f = [0f32; FRAME];
                for (k, s) in f.iter_mut().enumerate() { let t = (i * FRAME + k) as f32 / 48000.0; *s = if i < 300 { 0.9 * (6.283 * 200.0 * t).sin().signum() } else { 0.002 * (6.283 * 3100.0 * t).sin() }; }
                c.process(&mut f);
                for s in f { peak = peak.max(s.abs()); }
            }
            assert!(peak <= ceiling + 1e-4, "{kind:?}: peak {peak} over the ceiling {ceiling}");
        }
    }

    #[test]
    fn talking_starts_on_a_clear_window_and_outlasts_short_dips() {
        let mut t = Talking::new();
        t.window(TALK_OFF + 0.01); assert!(!t.on, "a faint maybe does not start it");
        t.window(TALK_ON + 0.01); assert!(t.on);
        for _ in 0..50 { t.window(TALK_OFF + 0.01); assert!(t.on, "still above the lower bar"); }
        for i in 0..TALK_HOLD_WINDOWS { t.window(0.0); assert!(t.on, "held through window {i}"); }
        t.window(0.0); assert!(!t.on);
    }

    #[test]
    fn strong_lets_an_unconfirmed_sound_through_only_briefly_and_then_only_speech() {
        let mut c = Confirm::new();
        // a crisp bag: voice-like to the pause mute, never confirmed
        for i in 0..CONFIRM_FRAMES { assert!(c.allow(true, false), "frame {i} of the benefit of the doubt"); }
        for _ in 0..500 { assert!(!c.allow(true, false), "cut, and it stays cut however long it goes on"); }
        // short gaps do not buy it another go
        for _ in 0..(CONFIRM_REGAIN_FRAMES - 1) { assert!(!c.allow(false, false)); }
        assert!(!c.allow(true, false));
        // a real voice opens at once, and keeps opening
        assert!(c.allow(true, true));
        for _ in 0..300 { assert!(c.allow(true, true)); }
        assert!(!c.allow(false, true), "the pause mute still decides inside speech");
        // after speech the next sound gets the benefit of the doubt again
        assert!(c.allow(true, false));
    }

    #[test]
    fn after_a_quiet_stretch_the_next_sound_is_given_a_moment_again() {
        let mut c = Confirm::new();
        for _ in 0..(CONFIRM_FRAMES + 5) { c.allow(true, false); }
        assert!(!c.allow(true, false));
        for _ in 0..CONFIRM_REGAIN_FRAMES { c.allow(false, false); }
        assert!(c.allow(true, false));
    }

    #[test]
    fn the_peak_shaper_leaves_normal_levels_alone_and_never_reaches_the_ceiling() {
        for ceil in [-3.0f32, -4.5, -6.0] {
            let c = 10f32.powf(ceil / 20.0);
            let mut f: Vec<f32> = (0..2000).map(|i| (i as f32 / 1000.0 - 1.0) * 1.2).collect();
            let before = f.clone();
            limit_peaks(&mut f, ceil);
            for (a, b) in before.iter().zip(&f) {
                if a.abs() <= c * CEIL_KNEE { assert_eq!(a, b, "{ceil} dB: {a} was touched below the knee"); }
                assert!(b.abs() <= c, "{ceil} dB: {a} -> {b} over the ceiling {c}");
                assert!(b.abs() >= a.abs().min(c * CEIL_KNEE) - 1e-6 && a.signum() == b.signum() || *a == 0.0);
            }
            assert!(f.windows(2).all(|w| w[1] >= w[0]), "monotone (no folding back)");
        }
        let mut g = [0.5f32, -0.9]; limit_peaks(&mut g, OUT_TRIM_DB); assert_eq!(g, [0.5, -0.9], "a ceiling at the fixed trim changes nothing");
    }

    #[test]
    fn a_shout_never_leaves_louder_than_the_ceiling_in_either_profile() {
        let ceiling = 10f32.powf(OUT_CEILING_DB / 20.0);
        for kind in [NsKind::Rnnoise, NsKind::FastEnh] {
            let mut cfg = crate::profiles::light(); cfg.ns.kind = kind;
            let Ok(mut c) = Chain::new(&cfg, None, 0.0, false) else { continue };
            for assume in [true, false] {
                crate::testing::assume_speech(assume);
                let mut peak = 0f32;
                for i in 0..400 {
                    let mut f = [0f32; FRAME];
                    // a very loud clipped voice-like square wave, then a very loud noise burst
                    for (k, s) in f.iter_mut().enumerate() { let t = (i * FRAME + k) as f32 / 48000.0; *s = if i < 200 { (6.283 * 180.0 * t).sin().signum().clamp(-1.0, 1.0) } else { ((i * 7919 + k * 104729) % 2000) as f32 / 1000.0 - 1.0 }; }
                    c.process(&mut f);
                    for s in f { peak = peak.max(s.abs()); }
                }
                assert!(peak <= ceiling + 1e-6, "{kind:?} assume_speech={assume}: peak {peak} over the ceiling {ceiling}");
                assert!(peak > 0.0);
            }
        }
        crate::testing::assume_speech(false);
    }
}
