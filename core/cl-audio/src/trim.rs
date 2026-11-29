//! Auto gain: follows the talker's level fast, brings everyone to the same loudness (a little under what Discord sends),
//! and never lifts the room.
//!
//! 1. Measure the talker's level at the microphone: a high percentile (`level_percentile`) of the last `level_window_s`
//!    of SPEECH frames only (frames the noise model is at least `min_speech_prob` sure are speech while the detector says
//!    someone is talking). Pauses, room noise and word tails never move it. A percentile of a short window follows a
//!    louder voice within a fraction of the window (a loud word is most of the top quarter) and a quieter one once most of
//!    the window has turned over, with no ripple from word to word.
//! 2. The gain wanted is `target - level`, kept inside `min_gain_db..max_gain_db` (a loud voice is turned down, a quiet one,
//!    looking away from the microphone, is turned up to `max_gain_db`).
//! 3. The gain walks there at `rate_down` (near instant: a lean-in is under control within a few frames) and `rate_up`
//!    (fast, but not so fast that a quiet word inside a sentence pumps it).
//! 4. NO NOISE LIFT. The noise floor the model leaves is measured in the frames that are not speech (the pauses and the gaps
//!    between words, after the noise model, before the gain). The gain is capped so that floor lifted by it stays under
//!    `noise_ceiling_dbfs` (WebRTC AGC2's "max output noise level"). Only frames well under the voice level count as room, and the
//!    floor rises slowly, so a quiet talker the detector lost for a moment or a burst of keyboard cannot pull the lift down. The cap never goes below `makeup_db` (a voice is never
//!    cut because of the room) and is not applied to the learned gain's target, only to what is applied.
//! 5. What is APPLIED is that gain only while a person is talking (`set_talking`, from the chain's speech detector with its
//!    hold). Between words and phrases it falls back to at most the make-up gain, so breathing, mouth noise and room noise are
//!    not lifted with the voice. The move is a ramp: `lift_attack_db_per_s` (about one frame) when talking starts,
//!    `lift_release_db_per_s` when it stops.
//!
//! The compressor in chain.rs holds loud bursts the gain has not reached yet; the limiter (apm.rs) catches peaks.
use crate::{config::Trim as Cfg, ns::Vad, FRAME};

/// Frames quieter than this at the mic are never taken for the talker (dBFS).
const LEVEL_FLOOR_DBFS: f32 = -85.0;
/// Longest level window, in frames (10 ms each).
const MAX_WIN: usize = 128;
/// No level until this many speech frames were heard (a word start alone is not a level).
const MIN_WIN: usize = 8;
/// A frame with a speech probability under this is room (it teaches the noise floor).
const NOISE_PROB: f32 = 0.1;
/// A frame teaches the floor only when it is at least this far under the voice level (dB): a quiet or distant talker the
/// detector lost for a moment is the voice, not the room, and must not pull the lift down with it.
const NOISE_BELOW_VOICE_DB: f32 = 15.0;
/// The noise floor follows a rise with this time constant: a fan coming on brings the cap down within a couple of seconds, a
/// keyboard burst or a cough the detector missed (a fraction of a second) barely moves it...
const FLOOR_RISE_S: f32 = 1.5;
/// ...and falls back no faster than this (dB per second), so a quiet moment does not hand the lift back at once.
const FLOOR_FALL_DB_PER_S: f32 = 6.0;
/// The floor never claims less than this (dBFS): digital silence from the model is not "no noise to cap against".
const FLOOR_MIN_DBFS: f32 = -100.0;

pub(crate) struct Trim {
    cfg: Cfg, vad: Vad, gain_db: f32, applied_db: f32,
    /// a person is talking right now (set by the chain before each frame); only matters with `lift_only_talking`
    talking: bool,
    /// the last `win_len` speech-frame levels (dBFS at the mic), as a ring
    win: [f32; MAX_WIN], win_len: usize, win_n: usize, win_i: usize,
    /// the voice level the gain follows, dBFS at the mic (the fast level, smoothed unless it stepped); None until enough speech was heard
    level: Option<f32>, a_level: f32, step_left: usize,
    /// post-noise-model floor in the non-speech frames, dBFS at the mic; None until a non-speech frame was seen
    floor: Option<f32>, floor_up: f32,
    buf: [f32; FRAME],
    pub last_vad: f32,
}
/// a shortfall (positive dB) is made up only by `ratio`; a voice above the target is turned down in full
fn lifted(d: f32, ratio: f32) -> f32 { if d > 0.0 { d * ratio.clamp(0.0, 1.0) } else { d } }
fn ms(x: &[f32]) -> f64 { x.iter().map(|&v| (v as f64) * (v as f64)).sum::<f64>() / x.len() as f64 }
fn ramp(frame: &mut [f32], a_db: f32, b_db: f32) {
    let g0 = 10f32.powf(a_db / 20.0); let g1 = 10f32.powf(b_db / 20.0);
    for (i, s) in frame.iter_mut().enumerate() { let t = (i + 1) as f32 / FRAME as f32; *s *= g0 + (g1 - g0) * t; }
}
impl Trim {
    pub fn new(cfg: &Cfg) -> Self {
        let dt = FRAME as f32 / 48000.0;
        let win_len = ((cfg.level_window_s / dt).round() as usize).clamp(MIN_WIN + 1, MAX_WIN);
        let mut t = Self { cfg: cfg.clone(), vad: Vad::new(), gain_db: 0.0, applied_db: 0.0, talking: true, win: [0.0; MAX_WIN], win_len, win_n: 0, win_i: 0, level: None, a_level: 1.0 - (-dt / cfg.level_tc_s.max(0.05)).exp(), step_left: 0,
            floor: None, floor_up: 1.0 - (-dt / FLOOR_RISE_S).exp(), buf: [0.0; FRAME], last_vad: 0.0 };
        t.set_gain_db(cfg.initial_db);
        t
    }
    pub fn gain_db(&self) -> f32 { self.gain_db }
    /// Tell the stage whether a person is talking in the frames about to be processed (default: yes).
    pub fn set_talking(&mut self, talking: bool) { self.talking = talking; }
    /// the gain applied to the last frame (dB)
    pub fn applied_db(&self) -> f32 { self.applied_db }
    /// the post-noise-model noise floor seen in the non-speech frames (dBFS at the mic); None until one was seen
    pub fn noise_floor_dbfs(&self) -> Option<f32> { self.floor }
    /// the most gain the noise floor allows (dB); never below `makeup_db`; unlimited until a floor was seen
    pub fn noise_cap_db(&self) -> f32 {
        match self.floor { Some(f) => (self.cfg.noise_ceiling_dbfs - f).max(self.cfg.makeup_db), None => f32::INFINITY }
    }
    /// Start from a previously used gain (clamped to the range). Non-finite values are ignored.
    pub fn set_gain_db(&mut self, g: f32) {
        if !g.is_finite() { return; }
        let (lo, hi) = self.range_db();
        let g = g.clamp(lo, hi);
        self.gain_db = g; self.applied_db = g;
    }
    /// The microphone changed: forget the old one's level and floor and start from `initial_db` (a remembered gain for the
    /// new mic, or the make-up gain). `applied_db` is left alone so the gain ramps over the next frame.
    pub fn reset_device(&mut self, initial_db: f32) {
        self.level = None; self.step_left = 0; self.floor = None; self.win_n = 0; self.win_i = 0; self.vad = Vad::new();
        let (lo, hi) = self.range_db();
        self.gain_db = if initial_db.is_finite() { initial_db.clamp(lo, hi) } else { self.cfg.makeup_db };
    }
    pub fn range_db(&self) -> (f32, f32) { (self.cfg.min_gain_db + self.cfg.makeup_db, self.cfg.max_gain_db + self.cfg.makeup_db) }
    /// measured voice level at the mic input, dBFS (percentile over the speech window); None until speech was heard
    pub fn level_dbfs(&self) -> Option<f32> { self.level }
    /// the gain a voice at `level` dBFS should get
    fn wanted_db(&self, level: f32) -> f32 { lifted(self.cfg.target_dbfs - level, self.cfg.lift_ratio).clamp(self.cfg.min_gain_db, self.cfg.max_gain_db) + self.cfg.makeup_db }
    /// stand-alone (no noise model): own detector on the gain-corrected input
    pub fn process(&mut self, frame: &mut [f32; FRAME]) {
        let g0 = 10f32.powf(self.gain_db / 20.0);
        for i in 0..FRAME { self.buf[i] = (frame[i] * g0).clamp(-1.0, 1.0); }
        let p = self.vad.prob(&self.buf);
        let det = *frame;
        self.process_cut(frame, &det, p, 0.0);
    }
    pub fn process_with(&mut self, frame: &mut [f32; FRAME], det: &[f32], p: f32) { self.process_cut(frame, det, p, 0.0) }
    /// after the noise model: measure `det` (denoised), apply to `frame`
    pub fn process_cut(&mut self, frame: &mut [f32; FRAME], det: &[f32], p: f32, _ns_cut_db: f32) {
        self.update(ms(det), p);
        let (g_old, g_new) = (self.applied_db, self.next_applied_db());
        ramp(frame, g_old, g_new); self.applied_db = g_new;
    }
    /// The gain for the next frame: the learned gain while talking (never above what the noise floor allows), otherwise at
    /// most the make-up gain, reached by a ramp.
    fn next_applied_db(&self) -> f32 {
        let learned = self.gain_db.min(self.noise_cap_db());
        let want = if self.talking || !self.cfg.lift_only_talking { learned } else { learned.min(self.cfg.makeup_db) };
        let dt = FRAME as f32 / 48000.0;
        let d = want - self.applied_db;
        if d >= 0.0 { self.applied_db + d.min(self.cfg.lift_attack_db_per_s.max(0.0) * dt) } else { self.applied_db + d.max(-self.cfg.lift_release_db_per_s.max(0.0) * dt) }
    }
    /// before the noise model: apply the current gain now...
    pub fn apply_pre(&mut self, frame: &mut [f32; FRAME]) { let g = self.next_applied_db(); ramp(frame, self.applied_db, g); self.applied_db = g; }
    /// ...then learn from the model's output, referred back to the mic level
    pub fn update_pre(&mut self, det: &[f32], p: f32, _ns_cut_db: f32) {
        let back = 10f64.powf(-(self.applied_db as f64) / 10.0);
        self.update(ms(det) * back, p);
    }
    /// the `level_percentile` of the speech window
    fn window_level(&self) -> f32 {
        let n = self.win_n.min(self.win_len);
        let mut t = [0f32; MAX_WIN];
        t[..n].copy_from_slice(&self.win[..n]);
        let k = (((n - 1) as f32 * self.cfg.level_percentile.clamp(0.0, 1.0)).round() as usize).min(n - 1);
        *t[..n].select_nth_unstable_by(k, |a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)).1
    }
    /// `power` = mean-square of the denoised voice referred to the mic input, `p` = speech probability
    fn update(&mut self, power: f64, p: f32) {
        self.last_vad = p;
        let l = (10.0 * (power + 1e-12).log10()) as f32;
        let dt = FRAME as f32 / 48000.0;
        // the room the noise model leaves: only frames where nobody is talking (a quiet consonant inside a word is not room)
        if p < NOISE_PROB && !self.talking && self.level.is_none_or(|v| l < v - NOISE_BELOW_VOICE_DB) {
            let l = l.max(FLOOR_MIN_DBFS);
            self.floor = Some(match self.floor { None => l, Some(f) => if l > f { f + self.floor_up * (l - f) } else { f - (f - l).min(FLOOR_FALL_DB_PER_S * dt) } });
        }
        // the talker: speech frames only
        if p >= self.cfg.min_speech_prob && l >= LEVEL_FLOOR_DBFS {
            self.win[self.win_i] = l; self.win_i = (self.win_i + 1) % self.win_len; self.win_n = (self.win_n + 1).min(self.win_len);
            if self.win_n >= MIN_WIN {
                let fast = self.window_level();
                // a step: follow the fast level exactly until it has had a whole window to settle, then back to smoothing
                if let Some(v) = self.level { if (fast - v).abs() > self.cfg.step_db { self.step_left = self.win_len; } }
                self.level = Some(match self.level { Some(v) if self.step_left == 0 => v + self.a_level * (fast - v), _ => fast });
                self.step_left = self.step_left.saturating_sub(1);
            }
        }
        // the gain follows the level (the level, not the gain, is what only speech moves)
        if let Some(lv) = self.level {
            let want = self.wanted_db(lv);
            self.gain_db += (want - self.gain_db).clamp(-self.cfg.rate_down_db_per_s * dt, self.cfg.rate_up_db_per_s * dt);
        }
        // no wind-up above what the room allows: when the room gets quieter the gain comes back at `rate_up`
        let cap = self.noise_cap_db();
        if self.gain_db > cap { self.gain_db = cap; }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cfg() -> Cfg { crate::profiles::light().trim }
    fn frame(db: f32) -> [f32; FRAME] { let a = 10f32.powf(db / 20.0) * 2f32.sqrt(); let mut f = [0f32; FRAME]; for (i, s) in f.iter_mut().enumerate() { *s = a * (6.283_185 * 200.0 * i as f32 / 48000.0).sin(); } f }
    fn step(t: &mut Trim, db: f32, p: f32) { let mut f = frame(db); let d = f; t.process_with(&mut f, &d, p); }
    fn settle(t: &mut Trim, db: f32, p: f32, secs: u32) { for _ in 0..secs * 100 { step(t, db, p); } }
    /// frames of a voice at `db`, returning the learned gain after each
    fn run(t: &mut Trim, db: f32, frames: usize) -> Vec<f32> { (0..frames).map(|_| { step(t, db, 1.0); t.gain_db() }).collect() }
    fn wanted(c: &Cfg, level: f32) -> f32 { super::lifted(c.target_dbfs - level, c.lift_ratio).clamp(c.min_gain_db, c.max_gain_db) + c.makeup_db }

    #[test]
    fn lifted_halves_a_shortfall_turns_an_excess_down_in_full_and_clamps_the_ratio() {
        assert_eq!(super::lifted(12.0, 0.5), 6.0, "a shortfall is made up by the ratio");
        assert_eq!(super::lifted(12.0, 1.0), 12.0);
        assert_eq!(super::lifted(12.0, 0.0), 0.0);
        assert_eq!(super::lifted(-8.0, 0.5), -8.0, "a voice above the target is turned down in full");
        assert_eq!(super::lifted(-8.0, 0.0), -8.0);
        assert_eq!(super::lifted(0.0, 0.5), 0.0);
        assert_eq!(super::lifted(12.0, 2.0), 12.0, "a ratio above 1 never lifts more than the shortfall");
        assert_eq!(super::lifted(12.0, -1.0), 0.0, "a negative ratio never turns a quiet voice down");
        let c = cfg();
        assert!(c.lift_ratio > 0.0 && c.lift_ratio < 1.0, "shipped profiles lift part of the way: {}", c.lift_ratio);
    }
    #[test]
    fn a_voice_gets_the_gain_that_lands_it_on_the_target_inside_the_range() {
        let c = cfg();
        for db in [c.target_dbfs, c.target_dbfs - 8.0, c.target_dbfs + 8.0, c.target_dbfs - 40.0, c.target_dbfs + 40.0] {
            let mut t = Trim::new(&c); settle(&mut t, db, 1.0, 10);
            assert!((t.gain_db() - wanted(&c, db)).abs() < 0.2, "{db} dBFS voice got {} dB, wanted {}", t.gain_db(), wanted(&c, db));
            assert!((t.level_dbfs().unwrap() - db).abs() < 0.05, "level {:?} for a steady {db} dBFS voice", t.level_dbfs());
        }
        assert_eq!(c.makeup_db, 0.0, "nobody is boosted for free");
        assert!(c.min_gain_db < -8.0, "a voice leaning in can be turned down by 10 dB");
    }
    #[test]
    fn a_voice_that_sits_back_is_lifted_to_within_2_db_inside_a_second_of_speech_and_never_overshoots() {
        let c = cfg();
        let mut t = Trim::new(&c); settle(&mut t, c.target_dbfs, 1.0, 10);
        let g0 = t.gain_db();
        let g = run(&mut t, c.target_dbfs - 16.0, 300);
        let want = wanted(&c, c.target_dbfs - 16.0); // half of the 16 dB shortfall with the shipped ratio
        assert!(want > g0 + 4.0, "the test must move the gain: {g0} -> {want}");
        assert!((g[99] - want).abs() < 2.0, "after 1 s of speech: {} dB, wanted {want}", g[99]);
        assert!(g.iter().all(|&v| v <= want + 0.3), "overshoot: {:?}", g.iter().cloned().fold(f32::MIN, f32::max));
        assert!(g[100..].iter().all(|&v| v >= want - 2.0), "falls back out of the 2 dB band");
    }
    #[test]
    fn a_voice_that_leans_in_is_turned_down_to_within_2_db_inside_a_third_of_a_second_and_never_undershoots() {
        let c = cfg();
        let mut t = Trim::new(&c); settle(&mut t, c.target_dbfs - 16.0, 1.0, 10);
        let g0 = t.gain_db();
        assert!((g0 - wanted(&c, c.target_dbfs - 16.0)).abs() < 0.2 && g0 > c.max_gain_db - 3.0, "the quiet voice was lifted first: {g0}");
        let g = run(&mut t, c.target_dbfs, 500);
        let want = wanted(&c, c.target_dbfs);
        assert!((g[29] - want).abs() < 2.0, "after 0.3 s: {} dB, wanted {want}", g[29]);
        assert!(g[29..].iter().all(|&v| v >= want - 2.0), "turned down too much: {:?}", g.iter().cloned().fold(f32::MAX, f32::min));
        assert!(g[0] > want + 2.0, "it is a move, not an instant jump of the whole thing");
    }
    #[test]
    fn a_louder_burst_inside_speech_is_turned_down_at_once_and_the_gain_comes_back_after_it() {
        let c = cfg();
        let mut t = Trim::new(&c); settle(&mut t, c.target_dbfs, 1.0, 10);
        let g0 = t.gain_db();
        let g = run(&mut t, c.target_dbfs + 12.0, 60); // 0.6 s of a shout
        assert!(g[40] < g0 - 8.0, "a 12 dB shout was met with {} dB (was {g0})", g[40]);
        let g = run(&mut t, c.target_dbfs, 400);
        assert!((g[399] - g0).abs() < 1.5, "back to normal: {} vs {g0}", g[399]);
    }
    #[test]
    fn the_talkers_own_phrase_to_phrase_dynamics_barely_move_it() {
        let c = cfg();
        let mut t = Trim::new(&c); settle(&mut t, c.target_dbfs, 1.0, 5);
        let mut all = vec![];
        for k in 0..8 { all.extend(run(&mut t, c.target_dbfs - if k % 2 == 0 { 0.0 } else { 4.0 }, 150)); } // 1.5 s a phrase, 4 dB apart
        let (lo, hi) = all.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        assert!(hi - lo < 3.0, "a 4 dB phrase-to-phrase difference moved the gain over a {lo}..{hi} dB range");
    }
    #[test]
    fn only_speech_moves_it_and_a_pause_keeps_the_gain() {
        let c = cfg();
        let mut t = Trim::new(&c);
        let g0 = t.gain_db();
        settle(&mut t, c.target_dbfs - 20.0, 0.2, 30); // room noise, never speech
        assert_eq!(t.gain_db(), g0);
        assert!(t.level_dbfs().is_none());
        settle(&mut t, c.target_dbfs - 12.0, 1.0, 20);
        let g = t.gain_db();
        settle(&mut t, c.target_dbfs - 40.0, 0.0, 60); // a minute of silence
        assert_eq!(t.gain_db(), g);
    }
    #[test]
    fn quiet_distant_speech_the_model_is_only_fairly_sure_of_still_counts() {
        let c = cfg();
        assert!(c.min_speech_prob <= 0.6, "the bar for teaching the level is {}", c.min_speech_prob);
        let mut t = Trim::new(&c); settle(&mut t, c.target_dbfs - 12.0, 0.6, 5);
        assert!(t.gain_db() > wanted(&c, c.target_dbfs - 12.0) - 2.0, "p = 0.6 speech taught nothing: {} dB", t.gain_db());
        let mut t = Trim::new(&c); settle(&mut t, c.target_dbfs - 12.0, c.min_speech_prob - 0.05, 5);
        assert!(t.level_dbfs().is_none(), "a frame under the bar taught the level");
    }
    #[test]
    fn a_restored_gain_is_clamped_and_kept_until_speech() {
        let c = cfg();
        let mut t = Trim::new(&c); t.set_gain_db(40.0);
        assert!((t.gain_db() - (c.max_gain_db + c.makeup_db)).abs() < 1e-3);
        settle(&mut t, -60.0, 0.0, 10);
        assert!((t.gain_db() - (c.max_gain_db + c.makeup_db)).abs() < 1e-3);
        t.set_gain_db(-40.0);
        assert!((t.gain_db() - (c.min_gain_db + c.makeup_db)).abs() < 1e-3);
    }

    // ---- no noise lift: the gain is capped by the floor the noise model leaves ----
    /// a room at `floor` dBFS in the pauses (nobody talking), then a very quiet voice that wants the full lift
    fn quiet_voice_in_a_room(c: &Cfg, floor: f32) -> Trim {
        let mut t = Trim::new(c);
        t.set_talking(false); settle(&mut t, floor, 0.0, 5);
        t.set_talking(true); settle(&mut t, c.target_dbfs - 30.0, 1.0, 10);
        t
    }
    #[test]
    fn the_lift_is_capped_so_the_floor_the_model_leaves_stays_under_the_ceiling() {
        let c = cfg();
        for floor in [-95.0f32, -75.0, -70.0, -65.0] {
            let t = quiet_voice_in_a_room(&c, floor);
            let cap = (c.noise_ceiling_dbfs - floor).max(c.makeup_db);
            let want = cap.min(c.max_gain_db + c.makeup_db);
            assert!((t.gain_db() - want).abs() < 0.2, "floor {floor}: learned {} dB, wanted {want}", t.gain_db());
            assert!((t.applied_db() - want).abs() < 0.2, "floor {floor}: applied {} dB, wanted {want}", t.applied_db());
            assert!(floor + t.applied_db() <= c.noise_ceiling_dbfs + 0.3 || t.applied_db() <= c.makeup_db + 0.01, "floor {floor} lifted to {}", floor + t.applied_db());
        }
    }
    #[test]
    fn a_loud_room_stops_the_lift_but_never_cuts_the_voice() {
        let c = cfg();
        let t = quiet_voice_in_a_room(&c, -45.0); // the cap would be negative
        assert!((t.gain_db() - c.makeup_db).abs() < 0.01 && (t.applied_db() - c.makeup_db).abs() < 0.01, "learned {} applied {}", t.gain_db(), t.applied_db());
        // a voice at the target in the same room keeps its gain of 0, not a cut
        let mut t = Trim::new(&c); t.set_talking(false); settle(&mut t, -45.0, 0.0, 5); t.set_talking(true); settle(&mut t, c.target_dbfs, 1.0, 5);
        assert!(t.gain_db().abs() < 0.3);
        // and a loud voice is still turned down in it
        settle(&mut t, c.target_dbfs + 8.0, 1.0, 5);
        assert!(t.gain_db() < -6.0, "{}", t.gain_db());
    }
    #[test]
    fn the_cap_follows_the_room_up_within_seconds_and_down_slowly_and_only_pauses_teach_the_floor() {
        let c = cfg();
        let mut t = Trim::new(&c);
        t.set_talking(false); settle(&mut t, -90.0, 0.0, 3);
        assert!(t.noise_cap_db() > 25.0);
        for _ in 0..20 { step(&mut t, -50.0, 0.0); } // a 0.2 s blip of noise (a key, a cough): it barely moves the cap
        assert!(t.noise_cap_db() > 22.0, "a 0.2 s blip pulled the cap to {}", t.noise_cap_db());
        settle(&mut t, -50.0, 0.0, 5); // the fan comes on and stays
        assert!(t.noise_floor_dbfs().unwrap() > -56.0 && t.noise_cap_db() < 6.0, "floor {:?} cap {}", t.noise_floor_dbfs(), t.noise_cap_db());
        settle(&mut t, -90.0, 0.0, 1); // quiet again: the cap does not spring back
        assert!(t.noise_floor_dbfs().unwrap() > -60.0, "{:?}", t.noise_floor_dbfs());
        settle(&mut t, -90.0, 0.0, 10);
        assert!(t.noise_floor_dbfs().unwrap() < -85.0, "{:?}", t.noise_floor_dbfs());
        // speech (talking) and speech-like frames (p high) never teach the floor
        let mut t = Trim::new(&c);
        t.set_talking(true); settle(&mut t, -60.0, 0.0, 3); assert!(t.noise_floor_dbfs().is_none(), "a quiet frame while someone talks is not the room");
        t.set_talking(false); settle(&mut t, -60.0, 0.9, 3); assert!(t.noise_floor_dbfs().is_none(), "speech is not the room");
    }
    #[test]
    fn a_quiet_talker_the_detector_loses_for_a_moment_does_not_pull_the_lift_down() {
        let c = cfg();
        let mut t = quiet_voice_in_a_room(&c, -95.0);
        let g = t.gain_db(); assert!(g > c.max_gain_db - 0.5, "{g}");
        let cap = t.noise_cap_db();
        // the voice goes on (at the level it had) but the detector says "not talking" and the model is not sure of it: for 2 s
        t.set_talking(false); settle(&mut t, quiet_db(&c), 0.0, 2);
        assert!(t.noise_floor_dbfs().unwrap() < -90.0 && t.noise_cap_db() >= cap - 0.5, "the voice taught the floor: {:?}", t.noise_floor_dbfs());
        t.set_talking(true);
        assert!(t.gain_db() >= g - 0.01, "the lift fell to {}", t.gain_db());
        // while frames 15 dB or more under the voice (the room) still count
        t.set_talking(false); settle(&mut t, quiet_db(&c) - 25.0, 0.0, 10);
        assert!(t.noise_floor_dbfs().unwrap() > quiet_db(&c) - 30.0 - 6.0, "the room under the voice is not learned: {:?}", t.noise_floor_dbfs());
    }
    #[test]
    fn a_lift_held_back_by_the_room_is_not_wound_up_and_comes_back_when_the_room_quiets() {
        let c = cfg();
        let mut t = quiet_voice_in_a_room(&c, -62.0); // cap about 2 dB
        assert!(t.gain_db() < 3.0, "{}", t.gain_db());
        t.set_talking(false); settle(&mut t, -95.0, 0.0, 12); t.set_talking(true);
        settle(&mut t, c.target_dbfs - 30.0, 1.0, 3);
        assert!(t.gain_db() > c.max_gain_db - 1.0, "the lift did not come back: {}", t.gain_db());
    }

    // ---- the voice lift is applied only while a person is talking ----
    fn quiet_db(c: &Cfg) -> f32 { c.target_dbfs - 30.0 }
    /// a trim whose learned gain has settled at the cap for a very quiet talker, talking all along
    fn lifted(c: &Cfg) -> Trim { let mut t = Trim::new(c); t.set_talking(true); settle(&mut t, quiet_db(c), 1.0, 20); t }
    /// the level of the pauses in these tests: far enough under everything that the noise cap never binds
    const PAUSE_DB: f32 = -95.0;

    #[test]
    fn the_lift_is_applied_in_full_while_talking() {
        let c = cfg(); let t = lifted(&c);
        assert!(t.gain_db() >= c.max_gain_db + c.makeup_db - 0.2, "learned {}", t.gain_db());
        assert_eq!(t.applied_db(), t.gain_db(), "talking: the whole learned gain is applied");
    }
    #[test]
    fn without_talking_the_applied_gain_is_at_most_the_makeup_gain_and_the_learned_gain_is_kept() {
        let c = cfg(); let mut t = lifted(&c); let learned = t.gain_db();
        t.set_talking(false);
        for _ in 0..100 { step(&mut t, PAUSE_DB, 0.0); }
        assert!(t.applied_db() <= c.makeup_db + 1e-3, "applied {} dB after a second without talking, make-up is {}", t.applied_db(), c.makeup_db);
        assert_eq!(t.gain_db(), learned, "the learned gain does not move without speech");
        let mut f = frame(-70.0); let d = f; t.process_with(&mut f, &d, 0.0);
        let out = 10.0 * (f.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / FRAME as f64).log10() as f32;
        assert!((out - (-70.0 + c.makeup_db)).abs() < 0.1, "non-speech came out at {out} dBFS");
    }
    #[test]
    fn the_lift_goes_and_comes_back_by_ramps_at_the_configured_speeds() {
        let c = cfg(); let mut t = lifted(&c); let lift = t.gain_db() - c.makeup_db;
        let dt = FRAME as f32 / 48000.0;
        t.set_talking(false);
        let mut prev = t.applied_db(); let mut frames = 0;
        while t.applied_db() > c.makeup_db + 1e-4 {
            step(&mut t, PAUSE_DB, 0.0); frames += 1;
            let d = prev - t.applied_db();
            assert!(d > 0.0 && d <= c.lift_release_db_per_s * dt + 1e-3, "frame {frames}: fell {d} dB");
            prev = t.applied_db(); assert!(frames < 1000);
        }
        let expect = (lift / (c.lift_release_db_per_s * dt)).ceil() as i32;
        assert!((frames - expect).abs() <= 1, "{lift} dB took {frames} frames, expected about {expect}");
        t.set_talking(true); let first = t.applied_db(); step(&mut t, quiet_db(&c), 1.0);
        let up = t.applied_db() - first;
        assert!(up > c.lift_release_db_per_s * dt && up <= c.lift_attack_db_per_s * dt + 1e-3, "first frame back up: {up} dB");
    }
    #[test]
    fn a_word_start_is_not_cut_the_lift_is_back_within_two_frames() {
        let c = cfg(); let mut t = lifted(&c);
        t.set_talking(false); for _ in 0..100 { step(&mut t, PAUSE_DB, 0.0); } // a pause: the lift is gone
        assert!(t.applied_db() <= c.makeup_db + 1e-3);
        t.set_talking(true);
        step(&mut t, quiet_db(&c), 1.0); step(&mut t, quiet_db(&c), 1.0);
        assert!(t.gain_db() - t.applied_db() < 1.0, "two frames after the detector said talking, applied {} of {}", t.applied_db(), t.gain_db());
    }
    #[test]
    fn with_the_gate_off_the_gain_is_applied_whether_or_not_anyone_talks() {
        let mut c = cfg(); c.lift_only_talking = false;
        let mut t = lifted(&c); t.set_talking(false);
        for _ in 0..50 { step(&mut t, PAUSE_DB, 0.0); }
        assert_eq!(t.applied_db(), t.gain_db());
    }
    #[test]
    fn a_restored_lifted_gain_is_not_applied_to_a_room_until_someone_talks() {
        let c = cfg(); let mut t = Trim::new(&c); t.set_talking(false);
        t.set_gain_db(c.makeup_db + c.max_gain_db); // a persisted gain from a quiet-mic call
        for _ in 0..100 { step(&mut t, -70.0, 0.0); }
        assert!(t.applied_db() <= c.makeup_db + 1e-3);
        assert!((t.gain_db() - (c.makeup_db + c.max_gain_db)).abs() < 1e-3 || t.gain_db() >= (c.noise_ceiling_dbfs + 70.0).min(c.max_gain_db) - 0.01, "kept for the first word (up to what the -70 dBFS room allows): {}", t.gain_db());
    }
}
