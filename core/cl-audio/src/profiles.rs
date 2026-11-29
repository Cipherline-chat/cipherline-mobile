//! The ONE place the pipeline numbers live.
//!
//! * [`light`]  = RNNoise at full strength -> auto gain -> limiter + high-pass.
//! * [`strong_fe`] = FastEnhancer B + S (two 16 kHz speech enhancers, averaged; `ns_fastenh.rs`) instead of RNNoise, same auto gain
//!   after it. "Strong" in builds without `dfn-core` (the page and the host without the deep model).
//! * [`strong`] (`dfn-core` builds: the Strong worker) = auto gain -> DeepFilterNet 3 low-delay -> limiter + high-pass.
//! * [`strong_std`] = as `strong` with the bundled standard DFN3 model, attenuation limited to 30 dB.
//!
//! A unit test deserialises `tests/fixtures/profiles/*.json` and asserts equality with these builders.
use crate::config::*;

/// Auto gain, shared by all profiles (reworked 2026-11-23 after the owner listened to the live lab: "everyone is too loud",
/// "it takes too long to react", "it sounds like it's boosting the noise in the background"). History: until then it was fitted
/// to a reference recording (the same take through Discord, WebRTC auto gain + Krisp, and raw, 2026-11-21): +2.5 dB for everyone,
/// a quiet stretch lifted at 1.9 dB/s, never a cut, which is Discord's slow behaviour and leaves a speaker who leans in
/// 10 dB too loud for 15 s and one who sits back 10 dB too quiet for 8-20 s.
///
/// Now: the talker's level is the 75th percentile of the last 0.4 s of SPEECH frames (the model is at least 50 % sure, the
/// detector says talking), smoothed over 1.2 s unless it steps by more than 6 dB (leaning in, sitting back, a shout), when it
/// is followed exactly for a window. The gain steers it to -22 dBFS inside -12..+16 dB, goes up at 30 dB/s at most and down
/// at 150 dB/s at most, with NO make-up gain. Measured on the owner's own voice with 12 dB / 10 dB steps: within 2 dB after
/// 0.6 s of sitting back, 0.3 s of leaning in. The target is 3 dB under what the old rule sent for the owner's own voice at his
/// normal distance (about 4-5 dB lower on the loud half of the reference takes, which the old rule never turned down), and
/// under Discord's. The lift is capped so the noise floor the model leaves in the pauses, lifted, stays under -60 dBFS
/// (`noise_ceiling_dbfs`; WebRTC AGC2's default is -50). Numbers and measurements: docs/worklog entry 2026-11-23.
///
/// Later the same day (owner, after the lab: "probably lift them less. I hate stuff being too loud"): a quiet voice gets only
/// HALF its shortfall below the target (`lift_ratio` 0.5), at most +10 dB. The quiet friend of take 2 then comes out at a
/// median -31.2 dBFS (Strong) against Discord's -32.8 (with full lift up to +16 dB it was -27.3); a voice louder than the
/// target is still turned down in full, and the owner's own normal voice moves only ~2 dB (median -29.6, was -27.9).
fn trim(pre: bool) -> Trim {
    Trim { enabled: true, target_dbfs: -22.0, min_gain_db: -12.0, max_gain_db: 10.0, lift_ratio: 0.5, makeup_db: 0.0, initial_db: 0.0, rate_up_db_per_s: 30.0, rate_down_db_per_s: 150.0, min_speech_prob: 0.5, level_window_s: 0.4, level_percentile: 0.75, level_tc_s: 1.2, step_db: 6.0, noise_ceiling_dbfs: -60.0, pre, lift_only_talking: true, lift_attack_db_per_s: 800.0, lift_release_db_per_s: 200.0 }
}

/// High-pass + limiter only. The adaptive gain stage is off: it was a second auto gain on top of the first.
fn apm() -> Apm {
    Apm {
        engine: ApmEngine::Sonora, hpf: true,
        agc2: Agc2 { enabled: true, adaptive: false, headroom_db: 11.5, max_gain_db: 45.0, initial_gain_db: 10.0, max_gain_change_db_per_second: 6.0, max_output_noise_level_dbfs: -50.0, fixed_gain_db: 0.0 },
    }
}

fn ns(kind: NsKind, atten_lim_db: Option<f32>) -> Ns {
    Ns { kind, mix: 1.0, atten_lim_db, post_filter: false, guard_margin_db: 8.0, guard_min_cut_db: 6.0, confirm_speech: false, pause_min_prob: 0.03, voice_cap: None }
}

/// Strong's voice cap: nothing the detector does not take for speech may be louder than the talker's own speech level.
/// Measured on the offline prototype (2026-11-22): the scores stay (9.74 / 6.83 against 9.74 / 6.82), the loud eating in
/// take 2 comes out about 3 dB quieter; the same cap without the detector gate lowered take 2's score.
/// NOT USED by `strong_fe` since the same day: on the live stage (with its decimator fixed, see `ns_fastenh.rs`) the cap
/// lowers take 2 by 0.2 points over six input shifts (6.41 with the cap, 6.62 without, the worst shift 5.82 against 6.51;
/// take 1 is 9.71 either way), so the models'
/// own treatment of crunches stays as it is. The cap and its tests stay for a profile that wants it.
#[allow(dead_code)]
const VOICE_CAP: VoiceCapCfg = VoiceCapCfg { margin_db: 0.0, max_speech_prob: 0.35 };

/// Light: RNNoise at full strength, in the page's own audio thread. It cannot drop out. (Until 2026-11-21 this was
/// "Strong"; the owner: "our strong should become the light mode and our strong needs to get better".)
pub(crate) fn light() -> Config { Config { trim: trim(false), ns: ns(NsKind::Rnnoise, None), apm: apm() } }
/// Strong in its in-page form: FastEnhancer-B and -S averaged (`ns_fastenh.rs`), then the same auto gain, compressor and
/// limiter as Light. The models remove non-speech themselves, so there is no confirm rule on top and the pause mute does
/// not ask for a minimum speech probability (as with `strong`), and the voice cap is off (see `VOICE_CAP`). It costs about 3 ms of
/// CPU per 16 ms hop and adds 64 ms of delay (3072 samples); the engine reports the exact delay. (Until 2026-11-22 this was RNNoise plus a confirm rule, `strong_rn`.)
pub(crate) fn strong_fe() -> Config { let mut n = ns(NsKind::FastEnh, None); n.confirm_speech = false; n.pause_min_prob = 0.0; n.voice_cap = None; Config { trim: trim(false), ns: n, apm: apm() } }
/// Strong proper: DeepFilterNet 3 low-delay (worker / host builds with `dfn-core`). The model removes non-speech itself,
/// so there is no confirm rule on top (measured on the 2026-11-21 eating take: the rule cost more of what Discord keeps
/// than it removed), and the pause mute does not ask the model's side detector for a minimum probability.
#[cfg_attr(not(feature = "dfn-core"), allow(dead_code))]
pub(crate) fn strong() -> Config { let mut n = ns(NsKind::Dfn3, None); n.pause_min_prob = 0.0; Config { trim: trim(true), ns: n, apm: apm() } }
#[cfg_attr(not(feature = "dfn-core"), allow(dead_code))]
pub(crate) fn strong_std() -> Config { let mut n = ns(NsKind::Dfn3, Some(30.0)); n.pause_min_prob = 0.0; Config { trim: trim(true), ns: n, apm: apm() } }

#[cfg(test)]
mod tests {
    use super::*;

    fn load(name: &str) -> Config {
        let p = format!("{}/tests/fixtures/profiles/{name}.json", env!("CARGO_MANIFEST_DIR"));
        let s = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{p}: {e}"));
        serde_json::from_str(&s).unwrap_or_else(|e| panic!("{p}: {e}"))
    }

    #[test]
    fn light_matches_rig_json() { assert_eq!(load("light"), light()); }
    #[test]
    fn strong_matches_rig_json() { assert_eq!(load("strong"), strong()); }
    #[test]
    fn strong_std_matches_rig_json() { assert_eq!(load("strong_std"), strong_std()); }
}
