//! Strong-profile watchdog: the model must never be allowed to delete a voice.
//!
//! In pre-leveller mode the level detector listens to the model's OUTPUT. If the model wrongly mutes a voice (the
//! synthetic "clipped shout, then normal speech" case with the real low-delay model does exactly that), the leveller
//! hears nothing, never raises the gain and the engine goes deaf for seconds. The loud-voice guard (ns.rs) only helps
//! for frames far above the tracked level; this one catches the rest.
//!
//! Rule, per 10 ms frame, all of:
//!
//! * loud: the model INPUT is within `LOUD_BELOW_REF_DB` (20 dB) of the tracked speech level (or above
//!   `LOUD_ABS_NO_REF_DBFS` while no speech has been learned yet), and above `LOUD_FLOOR_DBFS` in any case, so a
//!   quiet background voice (a TV in the next room) that the model is RIGHT to remove never counts;
//! * voiced: the input is periodic (the Guard's autocorrelation measure, 70-500 Hz pitch), so broadband noise (a
//!   vacuum cleaner, a fan, typing) never qualifies, AND RNNoise's speech detector on the input says speech
//!   (`VAD_IN_MIN`), so a tone, a whistle or music, which the model is right to remove, never qualifies either;
//! * deleted: the model output is more than `CUT_DB` below its input.
//!
//! After more than `TRIP_FRAMES` (300 ms) of such frames (pauses up to `GAP_FRAMES` between them do not reset the count)
//! the model is bypassed (crossfade to the input) until it recovers: the cut falls below `RECOVER_CUT_DB` for
//! `RECOVER_FRAMES`, or the input stops being loud+voiced for `QUIET_FRAMES`. `frames` counts the frames spent bypassed
//! (stats `watchdog_frames`).
use crate::FRAME;

pub(crate) const LOUD_BELOW_REF_DB: f32 = 20.0;
pub(crate) const LOUD_ABS_NO_REF_DBFS: f32 = -30.0;
pub(crate) const LOUD_FLOOR_DBFS: f32 = -42.0;
pub(crate) const VOICED_MIN: f32 = 0.55;
/// RNNoise speech probability of the INPUT: a periodic but non-speech sound (a tone, a whistle, music, a hum) is rightly removed by the model
pub(crate) const VAD_IN_MIN: f32 = 0.5;
pub(crate) const CUT_DB: f32 = 25.0;
pub(crate) const TRIP_FRAMES: u32 = 30; // > 300 ms of deleted voiced frames
pub(crate) const GAP_FRAMES: u32 = 50; // speech has pauses: a stretch of non-voiced / quiet frames up to 500 ms neither adds nor resets
pub(crate) const RECOVER_CUT_DB: f32 = 15.0;
pub(crate) const RECOVER_FRAMES: u32 = 5;
pub(crate) const QUIET_FRAMES: u32 = 20;
const RELEASE_STEP: f32 = 10.0 / 150.0; // 150 ms back to the model

/// What the watchdog looks at each frame.
#[derive(Clone, Copy)]
pub(crate) struct Obs { pub d: f32, pub w: f32, pub per: f32, pub vad_in: f32, pub reference: Option<f32> }

pub(crate) struct Watchdog { run: u32, gap: u32, on: bool, rec: u32, quiet: u32, m: f32, pub frames: u64 }

impl Watchdog {
    pub fn new() -> Self { Self { run: 0, gap: 0, on: false, rec: 0, quiet: 0, m: 0.0, frames: 0 } }
    pub fn reset(&mut self) { self.run = 0; self.gap = 0; self.on = false; self.rec = 0; self.quiet = 0; self.m = 0.0; }
    /// 0..1: how much of the input is currently passed around the model
    pub fn mix(&self) -> f32 { self.m }

    /// `d`/`w`: level (dBFS) of the model input / output, `per`: periodicity of the input, `vad_in`: speech probability of the input, `reference`: tracked speech
    /// level of the input. Blends `frame` towards `dry` while tripped.
    pub fn apply(&mut self, frame: &mut [f32; FRAME], dry: &[f32; FRAME], o: &Obs) {
        let Obs { d, w, per, vad_in, reference } = *o;
        let thr = match reference { Some(r) => (r - LOUD_BELOW_REF_DB).max(LOUD_FLOOR_DBFS), None => LOUD_ABS_NO_REF_DBFS };
        let loud = d > thr;
        let voiced = per >= VOICED_MIN && vad_in >= VAD_IN_MIN;
        let cut = d - w;
        if !self.on {
            if loud && voiced && cut > CUT_DB { self.run += 1; self.gap = 0; }
            else if loud && voiced { self.run = 0; self.gap = 0; }            // the model is passing a voice: all is well
            else { self.gap += 1; if self.gap > GAP_FRAMES { self.run = 0; } } // a pause / unvoiced sound: hold the evidence
            if self.run > TRIP_FRAMES { self.on = true; self.rec = 0; self.quiet = 0; }
        } else {
            if cut < RECOVER_CUT_DB { self.rec += 1; } else { self.rec = 0; }
            if loud && voiced { self.quiet = 0; } else { self.quiet += 1; }
            if self.rec >= RECOVER_FRAMES || self.quiet >= QUIET_FRAMES { self.on = false; self.run = 0; }
        }
        let m0 = self.m;
        self.m = if self.on { 1.0 } else { (m0 - RELEASE_STEP).max(0.0) };
        if self.on { self.frames += 1; }
        if m0 > 0.0 || self.m > 0.0 {
            for i in 0..FRAME { let t = (i + 1) as f32 / FRAME as f32; let m = m0 + (self.m - m0) * t; frame[i] += m * (dry[i] - frame[i]); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(wd: &mut Watchdog, n: usize, d: f32, w: f32, per: f32) { run_v(wd, n, d, w, per, 0.9) }
    fn run_v(wd: &mut Watchdog, n: usize, d: f32, w: f32, per: f32, vad: f32) {
        let dry = [0.1f32; FRAME];
        for _ in 0..n { let mut f = [0.0f32; FRAME]; wd.apply(&mut f, &dry, &Obs { d, w, per, vad_in: vad, reference: Some(-22.0) }); }
    }
    #[test] fn trips_only_after_300ms_of_voiced_deletion() {
        let mut wd = Watchdog::new();
        run(&mut wd, 30, -20.0, -60.0, 0.8);
        assert!(!wd.on);
        run(&mut wd, 1, -20.0, -60.0, 0.8);
        assert!(wd.on);
        assert!(wd.frames >= 1);
    }
    #[test] fn broadband_noise_never_trips() {
        let mut wd = Watchdog::new();
        run(&mut wd, 500, -20.0, -70.0, 0.2); // loud, deleted by the model (good!), but not periodic
        assert!(!wd.on && wd.frames == 0);
    }
    #[test] fn pauses_between_syllables_do_not_reset_the_evidence() {
        let mut wd = Watchdog::new();
        for _ in 0..3 { run(&mut wd, 12, -20.0, -90.0, 0.8); run(&mut wd, 20, -60.0, -90.0, 0.2); }
        assert!(wd.frames > 0, "3 syllables of 120 ms each with 200 ms pauses add up to 360 ms of deleted voice");
        let mut wd = Watchdog::new();
        run(&mut wd, 20, -20.0, -90.0, 0.8); run(&mut wd, 60, -60.0, -90.0, 0.2); // a pause longer than 500 ms forgets
        run(&mut wd, 20, -20.0, -90.0, 0.8);
        assert!(!wd.on);
    }
    #[test] fn a_passed_voice_resets_the_evidence() {
        let mut wd = Watchdog::new();
        for _ in 0..3 { run(&mut wd, 20, -20.0, -90.0, 0.8); run(&mut wd, 1, -20.0, -22.0, 0.8); }
        assert!(!wd.on);
    }
    #[test] fn a_periodic_non_speech_sound_never_trips() {
        let mut wd = Watchdog::new();
        run_v(&mut wd, 500, -20.0, -80.0, 0.95, 0.05); // a loud steady tone / whistle / music: periodic, RNNoise says not speech
        assert!(!wd.on && wd.frames == 0);
    }
    #[test] fn a_quiet_input_never_trips() {
        let mut wd = Watchdog::new();
        run(&mut wd, 500, -70.0, -100.0, 0.9); // below the floor
        assert!(!wd.on);
        let mut wd = Watchdog::new();
        run(&mut wd, 500, -45.0, -90.0, 0.9); // below the -42 dBFS floor and 23 dB under the tracked level (-22)
        assert!(!wd.on);
    }
    #[test] fn without_a_reference_needs_minus_30() {
        let mut wd = Watchdog::new();
        let dry = [0.1f32; FRAME];
        for _ in 0..40 { let mut f = [0.0f32; FRAME]; wd.apply(&mut f, &dry, &Obs { d: -35.0, w: -80.0, per: 0.9, vad_in: 0.9, reference: None }); }
        assert!(!wd.on);
        for _ in 0..40 { let mut f = [0.0f32; FRAME]; wd.apply(&mut f, &dry, &Obs { d: -25.0, w: -80.0, per: 0.9, vad_in: 0.9, reference: None }); }
        assert!(wd.on);
    }
    #[test] fn releases_when_the_model_recovers_or_the_voice_ends() {
        let mut wd = Watchdog::new();
        run(&mut wd, 40, -20.0, -60.0, 0.8);
        assert!(wd.on);
        run(&mut wd, 5, -20.0, -25.0, 0.8); // model back within 15 dB
        assert!(!wd.on);
        let mut wd = Watchdog::new();
        run(&mut wd, 40, -20.0, -60.0, 0.8);
        run(&mut wd, 20, -60.0, -90.0, 0.1); // the voice stopped
        assert!(!wd.on);
    }
    #[test] fn blends_to_the_input_and_back_smoothly() {
        let mut wd = Watchdog::new();
        let dry = [0.5f32; FRAME];
        let mut last = 0.0;
        for _ in 0..31 { let mut f = [0.0f32; FRAME]; wd.apply(&mut f, &dry, &Obs { d: -20.0, w: -60.0, per: 0.8, vad_in: 0.9, reference: Some(-22.0) }); last = f[FRAME - 1]; }
        assert!((last - 0.5).abs() < 1e-6, "{last}");
        let mut f = [0.0f32; FRAME];
        wd.apply(&mut f, &dry, &Obs { d: -20.0, w: -20.0, per: 0.8, vad_in: 0.9, reference: Some(-22.0) }); // (still on this frame: recovery needs 5)
        assert!(f[0] > 0.0);
    }
}
