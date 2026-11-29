//! Internal pipeline configuration. Field names and defaults match the offline rig's JSON so the built-in
//! profiles (see `profiles.rs`) can be checked against those JSON files in a unit test.
#![allow(dead_code)]

#[cfg(test)]
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(Deserialize), serde(default, deny_unknown_fields))]
pub(crate) struct Config {
    pub trim: Trim,
    pub ns: Ns,
    pub apm: Apm,
}
impl Default for Config {
    fn default() -> Self { Self { trim: Trim::default(), ns: Ns::default(), apm: Apm::default() } }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(Deserialize), serde(default, deny_unknown_fields))]
pub(crate) struct Trim {
    pub enabled: bool,
    /// Level the talker's voice is steered toward, dBFS (`level_percentile` of the denoised speech frames at the mic).
    pub target_dbfs: f32,
    /// The gain only moves inside this range (dB), plus `makeup_db` on top. A negative minimum turns a loud voice down.
    pub min_gain_db: f32,
    pub max_gain_db: f32,
    /// Share of a quiet voice's shortfall below `target_dbfs` that is made up (0..1). Below 1 a quiet talker is lifted part
    /// of the way, not all the way: the owner 2026-11-23, "probably lift them less. I hate stuff being too loud". A voice
    /// louder than the target is still turned down in full.
    pub lift_ratio: f32,
    /// Constant gain added to every talker (0 since 2026-11-23: nobody is boosted for free).
    pub makeup_db: f32,
    pub initial_db: f32,
    /// The fastest the gain goes UP toward the wanted value (dB per second), see `follow_up_per_db2`.
    pub rate_up_db_per_s: f32,
    /// The fastest the gain goes DOWN toward the wanted value (dB per second): near instant, see `follow_down_per_db2`.
    pub rate_down_db_per_s: f32,
    /// A frame teaches the level only when the noise model's speech probability is at least this (and the detector says talking).
    pub min_speech_prob: f32,
    /// The voice level is a percentile of the last `level_window_s` seconds OF SPEECH frames (pauses do not count).
    pub level_window_s: f32,
    /// ...which percentile (0..1): high, so a loud word is followed at once and a quiet one after most of the window.
    pub level_percentile: f32,
    /// The level the gain follows is smoothed (time constant `level_tc_s`, over speech frames) so the talker's own phrase-to-phrase
    /// dynamics do not pump it, EXCEPT that a change of more than `step_db` in the fast level (the percentile) takes over at once:
    /// leaning in, sitting back, a shout.
    pub level_tc_s: f32,
    pub step_db: f32,
    /// Output noise ceiling, dBFS: the lift is capped so the noise floor the model leaves (measured in the pauses) lifted
    /// by the gain stays under this (WebRTC AGC2's "max output noise level"). The cap never goes below `makeup_db`.
    pub noise_ceiling_dbfs: f32,
    /// apply the gain BEFORE the noise model; the detector still reads the model's output
    pub pre: bool,
    /// The voice lift (the gain above `makeup_db`) is applied only while the chain says a person is talking
    /// (`Talking` in chain.rs, hold included). Otherwise the applied gain falls back to `makeup_db`, so breathing, mouth
    /// noise, room noise and a crunch are not turned up with the voice. The learned gain itself never moves without speech.
    pub lift_only_talking: bool,
    /// how fast the lift comes back when talking starts (dB per second); about one frame for a full lift
    pub lift_attack_db_per_s: f32,
    /// how fast the lift is taken off when talking stops (dB per second)
    pub lift_release_db_per_s: f32,
}
impl Default for Trim {
    fn default() -> Self {
        Self { enabled: false, target_dbfs: -22.0, min_gain_db: -12.0, max_gain_db: 16.0, lift_ratio: 1.0, makeup_db: 0.0, initial_db: 0.0, rate_up_db_per_s: 30.0, rate_down_db_per_s: 150.0, min_speech_prob: 0.5, level_window_s: 0.4, level_percentile: 0.75, level_tc_s: 1.2, step_db: 6.0, noise_ceiling_dbfs: -60.0, pre: false, lift_only_talking: true, lift_attack_db_per_s: 800.0, lift_release_db_per_s: 200.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Deserialize), serde(rename_all = "lowercase"))]
pub(crate) enum NsKind { Off, Rnnoise, Dfn3, FastEnh }

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(Deserialize), serde(default, deny_unknown_fields))]
pub(crate) struct Ns {
    pub kind: NsKind,
    pub mix: f32,
    /// dfn3 only: max attenuation in dB (None = unlimited).
    pub atten_lim_db: Option<f32>,
    /// dfn3 only: DeepFilterNet post filter (beta 0.02).
    pub post_filter: bool,
    /// loud-sound protection: a frame this many dB above the tracked normal voice level bypasses the noise model (0 = off)
    pub guard_margin_db: f32,
    /// ...only when the model is cutting it by at least this much
    pub guard_min_cut_db: f32,
    /// Strong: a sound only stays on the air if the speech detector confirms it is a voice (vad.rs, chain.rs)
    pub confirm_speech: bool,
    /// the pause mute opens only when the noise model's own speech probability is at least this (chain.rs)
    pub pause_min_prob: f32,
    /// hold a sound the speech detector does not take for speech to the talker's own level plus a margin (chain.rs `VoiceCap`); None = off
    pub voice_cap: Option<VoiceCapCfg>,
}
impl Default for Ns {
    fn default() -> Self { Self { kind: NsKind::Off, mix: 1.0, atten_lim_db: None, post_filter: false, guard_margin_db: 0.0, guard_min_cut_db: 6.0, confirm_speech: false, pause_min_prob: 0.03, voice_cap: None } }
}

/// Voice cap settings: how far above the talker's own speech level (dB) a frame may be, and the detector probability
/// below which a frame counts as "not speech" and is held to that.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(test, derive(Deserialize), serde(deny_unknown_fields))]
pub(crate) struct VoiceCapCfg {
    pub margin_db: f32,
    /// only frames whose speech-detector probability is BELOW this are held; confident speech is never touched
    pub max_speech_prob: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Deserialize), serde(rename_all = "lowercase"))]
pub(crate) enum ApmEngine { Sonora }

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(Deserialize), serde(default, deny_unknown_fields))]
pub(crate) struct Apm {
    pub engine: ApmEngine,
    pub hpf: bool,
    pub agc2: Agc2,
}
impl Default for Apm {
    fn default() -> Self { Self { engine: ApmEngine::Sonora, hpf: false, agc2: Agc2::default() } }
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(Deserialize), serde(default, deny_unknown_fields))]
pub(crate) struct Agc2 {
    pub enabled: bool,
    /// Adaptive digital controller on/off (off = fixed gain + limiter only).
    pub adaptive: bool,
    pub headroom_db: f32,
    pub max_gain_db: f32,
    pub initial_gain_db: f32,
    pub max_gain_change_db_per_second: f32,
    pub max_output_noise_level_dbfs: f32,
    pub fixed_gain_db: f32,
}
impl Default for Agc2 {
    fn default() -> Self {
        Self { enabled: false, adaptive: true, headroom_db: 5.0, max_gain_db: 50.0, initial_gain_db: 15.0, max_gain_change_db_per_second: 6.0, max_output_noise_level_dbfs: -50.0, fixed_gain_db: 0.0 }
    }
}
