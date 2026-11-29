//! Behavioural tests of `Engine` on synthetic signals. The suite runs for Light always, and for Strong / StrongStd
//! when built with `--features dfn` (Strong uses the model at $CL_AUDIO_STRONG_MODEL if set, else falls back to StrongStd).
mod common;
use cl_audio::{Engine, NoiseProfile, Settings, FRAME};
use common::*;

fn level_of(e: &mut Engine, sp: &Speech, t0: f32, t1: f32, block: usize) -> f32 {
    let out = run(e, &sp.samples, block);
    assert!(all_finite_unit(&out));
    active_level(&out, sp, e.delay_samples(), t0, t1)
}

macro_rules! suite {
    ($m:ident, $profile:expr, $robust:expr) => {
        mod $m {
            use super::*;
            const P: NoiseProfile = $profile;
            /// `Off` has no noise model, so it makes no claim about hum or garbage-burst tolerance (its leveller VAD is fooled by both).
            const ROBUST: bool = $robust;
            /// DeepFilterNet's output level on this synthetic voice varies more second to second (and its recurrent state
            /// cannot be partially reset), so the device-switch comparisons get twice the slack.
            /// The in-page Strong's models (FastEnhancer) take the synthetic voice for partly noise unless it is clean: at 40 dB
            /// SNR its output level on this pulse-train voice wanders by 20 dB between mic levels (measured), at 60 dB it
            /// stays within ~2 dB of Light. The level tests that compare against a fixed range therefore use a cleaner voice for it.
            const CLEAN_VOICE: bool = cfg!(not(feature = "dfn-core")) && matches!(P, NoiseProfile::Strong);
            fn snr(db: f32) -> f32 { if CLEAN_VOICE { 60.0 } else { db } }
            /// a quiet voice: -50 dBFS for the others; the in-page Strong's models drop a voice that faint (their output there is not a level, it is a coin toss), so -42
            fn quiet_db() -> f32 { if CLEAN_VOICE { -42.0 } else { -50.0 } }
            const SLACK: f32 = if matches!(P, NoiseProfile::Strong | NoiseProfile::StrongStd) { 2.0 } else { 1.0 };

            #[test]
            fn original_sound_is_bit_exact_at_48k() {
                let sp = speech(5.0, 48000, -20.0, 30.0, 1);
                assert!(sp.samples.iter().all(|v| v.abs() < 1.0));
                let s = Settings { original_sound: true, ..settings(P) };
                for block in [480, 123, 1, 4096] {
                    let mut e = engine_with(&s, 48000);
                    let out = run(&mut e, &sp.samples, block);
                    assert_eq!(out.len(), sp.samples.len(), "block {block}");
                    assert!(out.iter().zip(&sp.samples).all(|(a, b)| a == b), "not bit-exact at block {block}");
                }
                assert_eq!(engine_with(&s, 48000).delay_samples(), 0);
            }

            #[test]
            fn original_sound_still_guards_bad_samples() {
                let s = Settings { original_sound: true, ..settings(P) };
                let mut e = engine_with(&s, 48000);
                let out = e.push(&[0.5, f32::NAN, f32::INFINITY, -f32::INFINITY, 100.0, -100.0, 0.25]);
                assert_eq!(out, vec![0.5, 0.0, 0.0, 0.0, 1.0, -1.0, 0.25]);
                let st = e.stats();
                assert_eq!(st.bad_samples, 3);
                assert_eq!(st.clamped, 2);
            }

            #[test]
            fn output_is_independent_of_block_size() {
                let sp = speech(6.0, 48000, -30.0, 35.0, 2);
                let reference = run(&mut engine(P, 48000), &sp.samples, 480);
                let mut rng = Rng::new(9);
                for block in [64usize, 128, 441, 1024, 4096, 0] {
                    let mut e = engine(P, 48000);
                    let out = if block == 0 {
                        let mut o = Vec::new(); let mut pos = 0;
                        while pos < sp.samples.len() { let n = (1 + rng.next_u32() as usize % 2000).min(sp.samples.len() - pos); e.push_into(&sp.samples[pos..pos + n], &mut o); pos += n; }
                        o
                    } else { run(&mut e, &sp.samples, block) };
                    assert_eq!(out.len(), reference.len(), "block {block}");
                    let d = out.iter().zip(&reference).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
                    assert!(d < 1e-6, "block {block}: max diff {d}");
                    assert!(e.queued_samples() < FRAME + 4800);
                }
            }

            #[test]
            fn any_sample_rate() {
                let sp48 = speech(8.0, 48000, -25.0, snr(35.0), 3);
                let base = level_of(&mut engine(P, 48000), &sp48, 4.0, 8.0, 480);
                for rate in [8000u32, 16000, 22050, 32000, 44100, 96000, 192000] {
                    let sp = at_rate(&sp48, rate); // the same scene as a device at this rate would capture it
                    let mut e = engine(P, rate);
                    let out = run(&mut e, &sp.samples, (rate / 100) as usize);
                    assert!(all_finite_unit(&out), "rate {rate}");
                    let want = (sp.samples.len() as u64 * 48000 / rate as u64) as i64;
                    assert!((out.len() as i64 - want).abs() <= 2 * FRAME as i64, "rate {rate}: {} vs {want}", out.len());
                    let l = active_level(&out, &sp, e.delay_samples(), 4.0, 8.0);
                    // 8 kHz is telephone-band: RNNoise removes ~9 dB of such a narrow signal and WebRTC AGC2 then
                    // over-compensates (~+12 dB hotter, limiter-protected). Known limitation, see README; bounded here.
                    let tol = if rate == 8000 { 15.0 } else { 5.0 };
                    println!("rate {rate}: level {l:.1} vs 48k {base:.1}");
                    assert!((l - base).abs() < tol, "rate {rate}: level {l} vs 48k {base}");
                    assert!(e.queued_samples() < FRAME + rate as usize / 10);
                }
            }

            #[test]
            fn rejects_unsupported_rates() {
                assert!(Engine::new(&settings(P), 7999).is_err());
                assert!(Engine::new(&settings(P), 384001).is_err());
                let mut e = engine(P, 48000);
                assert!(e.set_sample_rate(0).is_err());
                assert_eq!(e.push(&[0.0; 480]).len(), 480); // still usable
            }

            #[test]
            fn normal_quiet_and_hot_mics_follow_the_discord_fitted_rule() {
                let mut ls = vec![];
                for lvl in [-55.0f32, -40.0, -25.0, -10.0] {
                    let sp = speech(14.0, 48000, lvl, snr(40.0), 4);
                    ls.push(level_of(&mut engine(P, 48000), &sp, 7.0, 14.0, 480));
                }
                println!("output active levels for -55/-40/-25/-10: {ls:?}");
                // Auto gain (2026-11-23): every mic is brought toward the same level, a little under what Discord sends. A quiet one
                // is lifted only `lift_ratio` of the way (the owner: "I hate stuff being too loud"), up to the cap; a normal one is
                // left about alone; a hot one is turned DOWN in full (down to `min_gain_db`), the compressor only holds what the
                // gain is too slow for. So two quiet mics 15 dB apart come out (1 - lift_ratio) * 15 dB apart.
                let rule = cl_audio::testing::auto_gain_rule();
                let apart = (1.0 - rule.lift_ratio) * 15.0;
                assert!(ls[2] > -27.0 && ls[2] < -18.0, "a normal mic is brought to about the target: {ls:?}");
                assert!(ls[1] < ls[2] + 0.5 && (ls[2] - ls[1] - apart).abs() < 2.5 + (SLACK - 1.0), "a quiet mic is lifted its share of the way toward normal (about {apart} dB under it): {ls:?}");
                // the very quiet mic's share is capped by `max_gain_db` (and the noise cap); the thresholds are the fractions of the cap
                // the previous full-lift version of this test required (0.75, and 0.375 for the in-page Strong's models, which drop a faint voice)
                let least = rule.max_gain_db * if CLEAN_VOICE { 0.3 } else { 0.75 };
                assert!(ls[0] > -55.0 + least && ls[0] < ls[1], "a very quiet mic gets the lift up to the cap: {ls:?}");
                assert!(ls[3] > ls[2] - 2.5 && ls[3] < ls[2] + 3.5, "a hot mic is turned down to about where a normal one is, not left loud: {ls:?}");
                assert!(ls[3] < -17.0, "and well under what it was before the gain (-10 dBFS at the mic): {ls:?}");
            }

            #[test]
            fn garbage_bursts_never_escape_and_level_recovers() {
                if !ROBUST { return; }
                let sp = speech(12.0, 48000, -25.0, 40.0, 5);
                let clean_ref = level_of(&mut engine(P, 48000), &sp, 9.0, 12.0, 480);
                let mut x = sp.samples.clone();
                let r = 48000usize;
                for (start, v) in [(3 * r, f32::NAN), (4 * r, f32::INFINITY), (5 * r, f32::NEG_INFINITY), (6 * r, 100.0), (6 * r + 3000, -100.0)] {
                    for s in &mut x[start..start + 960] { *s = v; }
                }
                let mut e = engine(P, 48000);
                let out = run(&mut e, &x, 480);
                assert!(all_finite_unit(&out), "non-finite or > 1 in output");
                let st = e.stats();
                assert!(st.bad_samples >= 3 * 960, "{st:?}");
                assert!(st.clamped >= 2 * 960, "{st:?}");
                let l = active_level(&out, &sp, e.delay_samples(), 9.0, 12.0);
                assert!((l - clean_ref).abs() < 4.0, "after bursts {l} vs clean {clean_ref}");
            }

            #[test]
            fn digital_silence_mute_then_resume() {
                let r = 48000usize;
                let sp = speech(22.0, 48000, -25.0, 40.0, 6);
                let mut x = sp.samples.clone();
                for s in &mut x[8 * r..14 * r] { *s = 0.0; }
                for idle_skip in [true, false] {
                    let mut e = engine_with(&Settings { idle_skip, ..settings(P) }, 48000);
                    let mut out = Vec::new();
                    let mut muted_seen = false;
                    for (i, c) in x.chunks(480).enumerate() {
                        e.push_into(c, &mut out);
                        if i * 480 > 12 * r && i * 480 < 13 * r { muted_seen |= e.stats().muted_at_device; }
                    }
                    assert!(muted_seen, "muted_at_device never set (idle_skip {idle_skip})");
                    assert!(!e.stats().muted_at_device, "muted_at_device stuck after speech resumed");
                    let d = e.delay_samples();
                    // quiet during the mute, once the model's tail (DFN rings ~200 ms) has decayed
                    // (the window ends at the nominal input time of the resume: an STFT model smears the onset back by up to a window)
                    let quiet = &out[(8 * r + 14400 + d).min(out.len())..14 * r];
                    let worst = quiet.chunks(480).map(rms_dbfs).fold(-200f32, f32::max);
                    assert!(worst < -80.0, "output during mute {worst} dBFS (idle_skip {idle_skip})");
                    // no overshoot right after
                    let before = active_level(&out, &sp, d, 5.0, 8.0);
                    let after = active_level(&out, &sp, d, 14.0, 15.0);
                    println!("idle_skip {idle_skip}: before {before:.1} after {after:.1}");
                    assert!(after - before < 4.0, "overshoot {} dB", after - before);
                    let st = e.stats();
                    if idle_skip { assert!(st.idle_frames > 400, "{st:?}"); } else { assert_eq!(st.idle_frames, 0); }
                }
            }

            #[test]
            fn dc_offset_and_mains_hum_do_not_change_level() {
                if !ROBUST { return; }
                let sp = speech(12.0, 48000, -25.0, 40.0, 8);
                let clean = level_of(&mut engine(P, 48000), &sp, 6.0, 12.0, 480);
                let mut x = sp.samples.clone();
                for (i, s) in x.iter_mut().enumerate() { *s += 0.1; let _ = i; }
                let dc = active_level(&run(&mut engine(P, 48000), &x, 480), &sp, engine(P, 48000).delay_samples(), 6.0, 12.0);
                let mut y = sp.samples.clone();
                for (i, s) in y.iter_mut().enumerate() { let t = i as f32 / 48000.0; *s += 0.02 * (2.0 * std::f32::consts::PI * 60.0 * t).sin() + 0.01 * (2.0 * std::f32::consts::PI * 180.0 * t).sin(); }
                let hum = active_level(&run(&mut engine(P, 48000), &y, 480), &sp, engine(P, 48000).delay_samples(), 6.0, 12.0);
                println!("clean {clean:.1}  dc {dc:.1}  hum {hum:.1}");
                assert!((dc - clean).abs() < 3.0, "dc {dc} vs {clean}");
                assert!((hum - clean).abs() < 3.0, "hum {hum} vs {clean}");
            }

            #[test]
            fn rate_and_settings_changes_mid_stream_are_safe() {
                let mut e = engine(P, 48000);
                let mut out = Vec::new();
                let sp48 = speech(8.0, 48000, -40.0, 40.0, 10);
                for c in sp48.samples[..48000 * 5].chunks(480) { e.push_into(c, &mut out); }
                let g0 = e.device_gain_db();
                assert!(g0 > 5.0, "leveller should have learned a gain by now: {g0}");
                // sample-rate switches
                for rate in [16000u32, 44100, 8000, 48000] {
                    let before = e.device_gain_db();
                    e.set_sample_rate(rate).expect("rate");
                    assert_eq!(e.device_gain_db(), before, "set_sample_rate must not touch the learned gain");
                    let sp = speech(1.5, rate, -40.0, 40.0, 11);
                    out.clear();
                    for c in sp.samples.chunks((rate / 100) as usize) { e.push_into(c, &mut out); }
                    assert!(all_finite_unit(&out), "rate {rate}");
                }
                // settings switches keep the learned gain exactly
                let sp = speech(1.0, 48000, -40.0, 40.0, 12);
                for s in [
                    Settings { noise: NoiseProfile::Off, ..settings(P) },
                    Settings { auto_gain: false, manual_gain_db: 12.0, ..settings(P) },
                    Settings { original_sound: true, ..settings(P) },
                    settings(P),
                    Settings { noise: NoiseProfile::Light, ..settings(P) },
                ] {
                    let g = e.device_gain_db();
                    e.set_settings(&s).expect("settings");
                    assert_eq!(e.device_gain_db(), g, "device gain lost switching to {s:?}");
                    out.clear();
                    for c in sp.samples.chunks(480) { e.push_into(c, &mut out); }
                    assert!(all_finite_unit(&out), "{s:?}");
                    if s.auto_gain { assert!((e.device_gain_db() - g).abs() < 8.0); }
                }
            }

            #[test]
            fn manual_gain_when_auto_gain_is_off() {
                let sp = speech(6.0, 48000, -40.0, 40.0, 13);
                let at = |gain: f32| {
                    let s = Settings { auto_gain: false, manual_gain_db: gain, ..settings(P) };
                    let mut e = engine_with(&s, 48000);
                    level_of(&mut e, &sp, 2.0, 6.0, 480)
                };
                let (l0, l12, l20) = (at(0.0), at(12.0), at(20.0));
                println!("manual gain levels {l0:.1} {l12:.1} {l20:.1}");
                assert!((l12 - l0 - 12.0).abs() < 2.0, "{l0} {l12}");
                assert!((l20 - l0 - 20.0).abs() < 2.5, "{l0} {l20}");
            }

            // Auto gain ON + the mic-volume slider: the slider is a gain AHEAD of the leveller (a hotter mic), so a normal mic is levelled to
            // the same target, and a mic the leveller cannot lift fully (its max-boost cap) gets the extra.
            #[test]
            fn pre_gain_with_auto_gain_lifts_a_mic_the_leveller_cannot_but_leaves_a_normal_one() {
                let at = |input: f32, pre: f32| {
                    let sp = speech(14.0, 48000, input, snr(40.0), 4);
                    let s = Settings { manual_gain_db: pre, ..settings(P) };
                    level_of(&mut engine_with(&s, 48000), &sp, 7.0, 14.0, 480)
                };
                let quiet = quiet_db() - 10.0; // well under what the cap can reach
                let (q0, q12) = (at(quiet, 0.0), at(quiet, 12.0));
                println!("very quiet mic {quiet}: out {q0:.1} -> {q12:.1} with +12 dB pre-gain");
                assert!(q12 > q0 + 4.0, "the cap-limited mic must reach a higher level with pre-gain: {q0} -> {q12}");
                // A normal mic: the leveller takes most of a +6 dB boost back out (its rule is a soft target, not a hard one, so a hotter mic
                // still ends up a little louder: the same as a mic that really is 6 dB hotter, which is what pre-gain is).
                let (n0, n6, hot) = (at(-25.0, 0.0), at(-25.0, 6.0), at(-19.0, 0.0));
                println!("normal mic: out {n0:.1} -> {n6:.1} with +6 dB pre-gain (a mic 6 dB hotter: {hot:.1})");
                assert!(n6 - n0 < 3.0 + (SLACK - 1.0), "the leveller takes most of the boost back out, so a normal mic stays near the same level: {n0} -> {n6}");
                assert!((n6 - hot).abs() < 1.5 + (SLACK - 1.0), "pre-gain is exactly a hotter mic: {n6} vs {hot}");
            }

            #[test]
            fn pre_gain_back_at_zero_db_is_bit_identical_and_keeps_the_learned_gain() {
                let sp = speech(4.0, 48000, -40.0, 40.0, 21);
                let mut a = engine(P, 48000);
                let mut b = engine(P, 48000);
                b.set_settings(&Settings { manual_gain_db: 12.0, ..settings(P) }).expect("settings");
                b.set_settings(&settings(P)).expect("settings");
                assert_eq!(run(&mut a, &sp.samples, 480), run(&mut b, &sp.samples, 480), "0 dB must leave nothing behind");
                // moving the slider mid-call retargets the running chain: the learned gain and the noise model are untouched
                let g = a.device_gain_db();
                a.set_settings(&Settings { manual_gain_db: 9.0, ..settings(P) }).expect("settings");
                assert_eq!(a.device_gain_db(), g, "the learned gain survives a pre-gain change");
                assert!(all_finite_unit(&run(&mut a, &sp.samples, 480)));
            }

            #[test]
            fn persisted_device_gain_starts_settled() {
                let sp = speech(20.0, 48000, -50.0, 40.0, 14);
                let mut a = engine(P, 48000);
                let out_a = run(&mut a, &sp.samples, 480);
                let settled = active_level(&out_a, &sp, a.delay_samples(), 14.0, 20.0);
                let g = a.device_gain_db();
                assert!(g > cl_audio::testing::auto_gain_rule().max_gain_db - 1.0, "{g}"); // a very quiet voice sits at the cap
                let first_second = |gain: Option<f32>| {
                    let mut b = engine(P, 48000);
                    if let Some(g) = gain { b.set_initial_device_gain_db(g); }
                    let o = run(&mut b, &sp.samples[..48000], 480);
                    active_level(&o, &sp, b.delay_samples(), 0.3, 1.0)
                };
                let with = first_second(Some(g));
                let without = first_second(None);
                println!("settled {settled:.1}  first second with persisted gain {with:.1}  without {without:.1}  (g = {g:.1} dB)");
                assert!((with - settled).abs() < 4.0, "{with} vs {settled}");
                // Since 2026-11-23 the gain finds a quiet voice within a fraction of a second, so a cold start is nearly as good as a
                // persisted gain (it was 6 dB behind for the whole first second when the gain walked at 1.9 dB/s).
                assert!(without > with - 3.0, "a cold start must catch up inside the first second: {without} vs {with}");
            }

            #[test]
            fn initial_gain_setter_is_clamped_and_ignores_garbage() {
                let mut e = engine(P, 48000);
                e.set_initial_device_gain_db(1000.0);
                assert!(e.device_gain_db() <= 45.0 + 1e-3);
                e.set_initial_device_gain_db(-1000.0);
                assert!(e.device_gain_db() >= -25.0 - 1e-3);
                e.set_initial_device_gain_db(7.0);
                e.set_initial_device_gain_db(f32::NAN);
                assert_eq!(e.device_gain_db(), 7.0);
            }

            /// Run `a` then (optionally telling the engine the mic changed) `b`; return the active level of `b` in [t0, t1) s after the switch.
            fn switch_level(a: &Speech, b: &Speech, tell: bool, t0: f32, t1: f32) -> f32 {
                let all = concat(&[Speech { samples: a.samples.clone(), active: a.active.clone(), rate: 48000 }, Speech { samples: b.samples.clone(), active: b.active.clone(), rate: 48000 }]);
                let mut e = engine(P, 48000);
                let mut out = Vec::new();
                for c in a.samples.chunks(480) { e.push_into(c, &mut out); }
                if tell { e.device_changed(None); }
                for c in b.samples.chunks(480) { e.push_into(c, &mut out); }
                assert!(all_finite_unit(&out));
                let ta = a.samples.len() as f32 / 48000.0;
                active_level(&out, &all, e.delay_samples(), ta + t0, ta + t1)
            }
            fn fresh_level(b: &Speech, t0: f32, t1: f32) -> f32 {
                let mut e = engine(P, 48000);
                let out = run(&mut e, &b.samples, 480);
                active_level(&out, b, e.delay_samples(), t0, t1)
            }

            #[test]
            fn device_changed_quiet_to_hot_and_back() {
                let quiet = speech(20.0, 48000, quiet_db(), snr(40.0), 21);
                let hot = clipped(speech(8.0, 48000, -12.0, snr(40.0), 22));
                let l = switch_level(&quiet, &hot, true, 1.0, 2.0);
                let f = fresh_level(&hot, 1.0, 2.0);
                println!("quiet->hot (told): {l:.1} vs fresh {f:.1}");
                assert!((l - f).abs() < 3.0 * SLACK, "{l} vs fresh {f}");
                let hot20 = clipped(speech(20.0, 48000, -12.0, snr(40.0), 23));
                let quiet8 = speech(8.0, 48000, quiet_db(), snr(40.0), 24);
                let l = switch_level(&hot20, &quiet8, true, 1.0, 2.0);
                let f = fresh_level(&quiet8, 1.0, 2.0);
                println!("hot->quiet (told): {l:.1} vs fresh {f:.1}");
                assert!((l - f).abs() < 3.0 * SLACK, "{l} vs fresh {f}");
            }

            /// Nobody calls `device_changed`: the leveller's self-healing rules must still recover from a 38 dB step.
            /// Measured with this synth: quiet->hot converges in ~10 s (the rule needs 4 s of speech far ABOVE the learned
            /// level, and the slow tracker erodes the gap while it waits); hot->quiet recovers within ~4 s of the 2 s rule
            /// firing but settles 5-7 dB below a fresh engine (stale AGC2 / noise-cap state, which only `device_changed` clears).
            #[test]
            fn unannounced_mic_change_self_heals() {
                if !ROBUST { return; }
                let quiet = speech(20.0, 48000, quiet_db(), snr(40.0), 21);
                let hot = clipped(speech(16.0, 48000, -12.0, 40.0, 22));
                // Nobody told the engine: the level average (6 s of speech) walks to the new voice, so the gain is coming
                // down by 11-14 s and the limiter holds the peaks meanwhile.
                let early = switch_level(&quiet, &hot, false, 0.0, 2.0);
                let l = switch_level(&quiet, &hot, false, 11.0, 14.0);
                let f = fresh_level(&hot, 11.0, 14.0);
                println!("quiet->hot (silent): {early:.1} at 0-2 s, {l:.1} at 11-14 s vs fresh {f:.1}");
                // (was 5 dB before the compressor threshold went from -9 to -11 and the peak ceiling from -1 to -6 dBFS: the hot
                // voice is held lower at the start now, so there is less to come down from; the settled level is unchanged)
                assert!(l < early - 3.0, "the gain must be coming down: {early} -> {l}");
                // The other direction (hot -> quiet with nobody telling the engine) heals slowly on purpose: the level follows
                // quieter speech ten times more slowly so a quiet voice in the room cannot raise the gain. A real microphone
                // change is announced (`device_changed`, see the test above), which starts over at once.
                let hot20 = clipped(speech(20.0, 48000, -12.0, snr(40.0), 23));
                let quiet20 = speech(20.0, 48000, -50.0, 40.0, 24);
                let early = switch_level(&hot20, &quiet20, false, 0.0, 2.0);
                let l = switch_level(&hot20, &quiet20, false, 14.0, 18.0);
                println!("hot->quiet (silent): {early:.1} at 0-2 s, {l:.1} at 14-18 s");
                assert!(l > early, "the gain must be rising: {early} -> {l}");
            }

            /// Owner report 2026-11-20: after someone had been quiet for a while, their first words sounded clipped.
            /// Cause: the leveller kept (a) the whisper lift earned by quiet room sounds and (b) a downward relearn made
            /// from much quieter speech in the room, and played the returning voice with that gain. The first second
            /// back must sit at the level the voice had before the pause.
            #[test]
            fn first_words_after_a_long_quiet_spell_are_not_boosted() {
                if !ROBUST || matches!(P, NoiseProfile::Strong | NoiseProfile::StrongStd) { return; }
                // Not covered (measured, see worklog 2026-11-20-audio-postquiet-boost): 30 s of CONTINUOUS speech only ~20 dB
                // softer drags the slow tracker down legitimately; the returning voice is then ~10 dB hot for a few seconds.
                // Every fix tried for that cost 3 dB of level on a lean-back talker, so it is left as is.
                for (name, quiet_dbfs) in [("far quieter talker in the room", -64.0f32)] {
                    let before = speech(15.0, 48000, -30.0, 40.0, 61);
                    let mut room = speech(30.0, 48000, quiet_dbfs, 30.0, 62);
                    for a in room.active.iter_mut() { *a = false; }
                    let after = speech(6.0, 48000, -30.0, 40.0, 63);
                    let all = concat(&[before, room, after]);
                    let mut e = engine(P, 48000);
                    let out = run(&mut e, &all.samples, 480);
                    assert!(all_finite_unit(&out));
                    let d = e.delay_samples();
                    let steady = active_level(&out, &all, d, 8.0, 15.0);
                    let first = active_level(&out, &all, d, 45.0, 46.0);
                    let settled = active_level(&out, &all, d, 48.0, 51.0);
                    println!("{name}: steady {steady:.1}, first second back {first:.1}, 3-6 s back {settled:.1}");
                    assert!(first < steady + 11.0 && first < -8.0, "{name}: first words {first} vs steady {steady} (the compressor must hold them)");
                    assert!((settled - steady).abs() < 7.0, "{name}: {settled} vs steady {steady}");
                }
            }

            /// Manual gate: off by default and inaudible when off; with a threshold between the room and the voice it
            /// silences the room, passes the voice at its normal level and does not chop word onsets.
            #[test]
            fn manual_gate_is_static_and_off_by_default() {
                let voice = speech(12.0, 48000, -30.0, 40.0, 71);
                let mut room = speech(6.0, 48000, -62.0, 20.0, 72);
                for a in room.active.iter_mut() { *a = false; }
                let voice2 = speech(6.0, 48000, -30.0, 40.0, 73);
                let all = concat(&[voice, room, voice2]);
                let mut plain = engine(P, 48000);
                assert!(plain.gate_threshold_dbfs().is_none() && plain.gate_open());
                let a = run(&mut plain, &all.samples, 480);
                let mut gated = engine(P, 48000);
                gated.set_gate_threshold_dbfs(Some(-48.0));
                let b = run(&mut gated, &all.samples, 480);
                assert!(all_finite_unit(&b));
                let d = gated.delay_samples();
                // the room (13-17.5 s) is silent with the gate, and was not without it
                let seg = |x: &[f32], t0: f32, t1: f32| rms_dbfs(&x[d + (t0 * 48000.0) as usize..d + (t1 * 48000.0) as usize]);
                println!("room: plain {:.1}, gated {:.1}", seg(&a, 13.0, 17.5), seg(&b, 13.0, 17.5));
                assert!(seg(&b, 13.0, 17.5) < -90.0, "gate leaks: {}", seg(&b, 13.0, 17.5));
                assert!(seg(&a, 13.0, 17.5) > -85.0, "the ungated room should be audible in this test");
                // the voice is untouched: same level as without the gate, before and after the gap (onsets included)
                for (t0, t1) in [(6.0f32, 12.0f32), (18.0, 19.0), (19.0, 24.0)] {
                    let (la, lb) = (active_level(&a, &all, d, t0, t1), active_level(&b, &all, d, t0, t1));
                    println!("voice {t0}-{t1} s: plain {la:.1}, gated {lb:.1}");
                    assert!((la - lb).abs() < 1.0, "{t0}-{t1}: {lb} vs {la}");
                }
                // a threshold above the voice silences everything; turning the gate off restores it; garbage turns it off
                gated.set_gate_threshold_dbfs(Some(-5.0));
                let c = run(&mut gated, &all.samples[..48000 * 6], 480);
                assert!(rms_dbfs(&c[48000 * 2..]) < -90.0);
                gated.set_gate_threshold_dbfs(Some(f32::NAN));
                assert!(gated.gate_threshold_dbfs().is_none());
            }

            #[test]
            fn a_shout_takes_the_lift_away_and_it_walks_back() {
                // (Before the Strong watchdog the real low-delay DFN3 model muted speech for ~6 s after a clipped 3 s shout here.)
                let normal = speech(15.0, 48000, -30.0, 40.0, 31);
                let shout = clipped(speech(3.0, 48000, -10.0, 40.0, 32));
                let after = speech(6.0, 48000, -30.0, 40.0, 33);
                let all = concat(&[normal, shout, after]);
                let mut e = engine(P, 48000);
                let out = run(&mut e, &all.samples, 480);
                assert!(all_finite_unit(&out));
                let d = e.delay_samples();
                let before = active_level(&out, &all, d, 10.0, 15.0);
                let later = active_level(&out, &all, d, 20.0, 23.0);
                println!("before shout {before:.1}, 2 s after {later:.1}");
                // The gain turns a shout down at once (it is 20 dB louder than the voice) and is back where it was a moment after:
                // no lingering dip ("turns me down too much"), no lingering lift.
                let during = active_level(&out, &all, d, 16.0, 18.0);
                println!("during the shout {during:.1}");
                assert!(during < before + 12.0, "the shout (20 dB louder at the mic) came out {during} vs {before}");
                let tol = 2.5 + (SLACK - 1.0); // the in-page Strong's models wander 1 dB more (it was already 2.3 of 2.5 at full lift)
                assert!(later > before - tol && later < before + tol, "2 s after the shout: {later} vs {before}");
                let later2 = active_level(&out, &all, d, 22.0, 24.0);
                assert!((later2 - before).abs() < tol, "and it stays there: {later2} vs {before}");
            }

            /// The owner's complaints (2026-11-23): sitting back, "I am quiet for 10-20 s before it starts turning me up", and leaning
            /// in, "I am too loud and it turns me down too much". On a synthetic voice the detector rejects, so `assume_speech`.
            /// Windows are 1 s of the voice's own active samples; the gain acts on the level the model leaves, so the figures
            /// are the whole chain's: within 2 dB of normal one second after the voice drops 12 dB, within 2 dB 0.3 s after it
            /// rises 10 dB, and never more than 2 dB under normal afterwards.
            #[test]
            fn sitting_back_and_leaning_in_are_followed_within_a_second_and_a_third_of_a_second() {
                if P == NoiseProfile::Off { return; } // no noise model, no detector: the leveller runs on its own detector, which is not what this is about
                cl_audio::testing::assume_speech(true);
                let normal_db = -23.0f32;
                let seg = |db: f32, seed: u64| speech(10.0, 48000, db, snr(40.0), seed);
                let all = concat(&[seg(normal_db, 61), seg(normal_db - 12.0, 62), seg(normal_db + 10.0, 63), seg(normal_db, 64)]);
                let mut e = engine(P, 48000);
                let out = run(&mut e, &all.samples, 480);
                cl_audio::testing::assume_speech(false);
                let d = e.delay_samples();
                let w = |a: f32, b: f32| active_level(&out, &all, d, a, b);
                let normal = w(6.0, 10.0);
                println!("{P:?}: normal {normal:.1}; sat back: 0-1 s {:.1}, 1-2 s {:.1}, 2-4 s {:.1}; leaned in: 0-0.3 s {:.1}, 0.3-1.3 s {:.1}, 2-4 s {:.1}; back: 1-2 s {:.1}",
                    w(10.0, 11.0) - normal, w(11.0, 12.0) - normal, w(12.0, 14.0) - normal, w(20.0, 20.3) - normal, w(20.3, 21.3) - normal, w(22.0, 24.0) - normal, w(31.0, 32.0) - normal);
                assert!((w(10.0, 11.0) - normal) < -4.0, "the drop is real: {}", w(10.0, 11.0) - normal);
                // Sitting back 12 dB: the gain makes up only `lift_ratio` of it, so the voice settles (1 - lift_ratio) * 12 dB under
                // normal (normal sits at the target here), and must be there within 2 dB one second after the drop. Leaning in 10 dB
                // puts the voice over the target, which is turned down in full: back to normal within 2 dB.
                let sat_back = -(1.0 - cl_audio::testing::auto_gain_rule().lift_ratio) * 12.0;
                for (a, b, what, want) in [(11.0, 12.0, "1-2 s after sitting back", sat_back), (12.0, 15.0, "later while sat back", sat_back), (20.3, 21.3, "0.3-1.3 s after leaning in", 0.0), (21.3, 25.0, "later while leaned in", 0.0), (31.0, 33.0, "1-3 s after coming back", 0.0)] {
                    let l = w(a, b) - normal;
                    assert!((l - want).abs() < 2.0 + (SLACK - 1.0), "{what}: {l:+.1} dB from normal, wanted {want:+.1} (2 dB for Light; the in-page Strong gets 1 dB more: its models settle on the quieter voice over the first second)");
                }
                assert!(w(20.0, 20.3) - normal > -3.0, "leaning in is never met by a drop below normal");
            }

            #[test]
            fn set_sample_rate_alone_keeps_the_learned_gain() {
                let sp = speech(10.0, 48000, -45.0, 40.0, 41);
                let mut e = engine(P, 48000);
                run(&mut e, &sp.samples, 480);
                let g = e.device_gain_db();
                e.set_sample_rate(44100).expect("rate");
                assert_eq!(e.device_gain_db(), g);
                e.device_changed(Some(7.0));
                assert_eq!(e.device_gain_db(), 7.0);
                e.device_changed(None);
                assert!(e.device_gain_db().abs() < 0.01, "a new microphone starts at the make-up gain (0 dB since 2026-11-23): {}", e.device_gain_db());
            }

            #[test]
            fn huge_pushes_are_processed_in_bounded_slices() {
                let sp = speech(30.0, 44100, -30.0, 40.0, 15);
                let mut e = engine(P, 44100);
                let out = e.push(&sp.samples); // one 30 s push
                assert!(all_finite_unit(&out));
                assert!(e.queued_samples() < FRAME + 4410 + 1000);
                assert!((out.len() as i64 - (sp.samples.len() as i64 * 48000 / 44100)).abs() <= 2 * FRAME as i64);
            }

            /// The voice lift (the gain above the make-up gain) is applied only while the speech detector says a person is
            /// talking. The synthetic voice is one the detector rejects, so "not talking" is the real detector's verdict
            /// and "talking" is `assume_speech(true)`.
            fn lift_run(talking_from: [bool; 3], sp: &Speech) -> (Vec<f32>, usize) {
                // 0-25 s: learn a very quiet voice (lifts the gain to its cap), 25-26 s, 26 s on
                let mut e = engine(P, 48000);
                let mut out = Vec::new();
                for (i, (a, b)) in [(0usize, 25usize), (25, 26), (26, 30)].into_iter().enumerate() {
                    cl_audio::testing::assume_speech(talking_from[i]);
                    for c in sp.samples[a * 48000..b * 48000].chunks(480) { e.push_into(c, &mut out); }
                }
                cl_audio::testing::assume_speech(true);
                (out, e.delay_samples())
            }

            #[test]
            fn the_voice_lift_is_applied_only_while_the_detector_says_talking() {
                if P == NoiseProfile::Off { return; } // no noise model, no detector: it always counts as talking
                let sp = speech(30.0, 48000, quiet_db(), snr(40.0), 31);
                let (talk, d) = lift_run([true, true, true], &sp);
                let (still, _) = lift_run([true, false, false], &sp);
                let (back, _) = lift_run([true, false, true], &sp);
                let lifted = active_level(&talk, &sp, d, 26.5, 30.0);
                let not_lifted = active_level(&still, &sp, d, 26.5, 30.0);
                println!("{P:?}: the same voice at 26.5-30 s: talking {lifted:.1} dBFS, not talking {not_lifted:.1} dBFS");
                assert!(lifted - not_lifted > 8.0, "without talking the lift (up to 14 dB) must be off: {lifted} vs {not_lifted}");
                // talking again at 26 s: the word starts are not cut, the lift is back well inside half a second
                let again = active_level(&back, &sp, d, 26.5, 30.0);
                assert!((again - lifted).abs() < 1.5, "talking again: {again} vs always talking {lifted}");
                // and the first 200 ms after the detector says talking are not lost either
                let (a0, b0) = (active_level(&back, &sp, d, 26.0, 26.5), active_level(&talk, &sp, d, 26.0, 26.5));
                assert!(a0 > b0 - 4.0, "the first 0.5 s after talking resumed: {a0} vs {b0}");
            }

            #[test]
            fn input_clip_count_and_stats() {
                let mut e = engine(P, 48000);
                let mut x = vec![0.01f32; 4800];
                for s in &mut x[100..110] { *s = 1.0; }
                for s in &mut x[200..205] { *s = -0.9995; }
                e.push(&x);
                let st = e.take_stats();
                assert_eq!(st.input_clip_count, 15);
                assert_eq!(st.frames, 10);
                assert_eq!(e.stats().input_clip_count, 0);
                assert_eq!(e.stats().frames, 0);
            }

            #[test]
            #[ignore = "10 minute soak; run with: cargo test --release -- --ignored soak"]
            fn soak_ten_minutes() {
                let rate = 44100u32;
                let sp = speech(600.0, rate, -35.0, 40.0, 16);
                let mut e = engine(P, rate);
                let mut out = Vec::new();
                let block = 441usize;
                let mut max_q = 0;
                for c in sp.samples.chunks(block) { e.push_into(c, &mut out); max_q = max_q.max(e.queued_samples()); }
                let d = e.delay_samples();
                let (m2, m10) = (active_level(&out, &sp, d, 120.0, 180.0), active_level(&out, &sp, d, 540.0, 600.0));
                println!("minute 2-3 {m2:.2} dBFS, minute 9-10 {m10:.2} dBFS, max queued {max_q}, stats {:?}", e.stats());
                assert!(all_finite_unit(&out));
                assert!((m10 - m2).abs() < 1.0, "drift {} dB", m10 - m2);
                assert!(max_q < FRAME + 4410 + 441, "queue grew to {max_q}");
                assert_eq!(e.stats().resets, 0);
            }
        }
    };
}

suite!(light, NoiseProfile::Light, true);
suite!(noise_off, NoiseProfile::Off, false);
#[cfg(not(feature = "dfn-core"))]
suite!(strong_in_page, NoiseProfile::Strong, true);
#[cfg(feature = "dfn-core")]
suite!(strong_std, NoiseProfile::StrongStd, true);
#[cfg(feature = "dfn-core")]
suite!(strong, NoiseProfile::Strong, true);

#[test]
fn defaults() {
    let s = Settings::default();
    assert_eq!(s.noise, NoiseProfile::Light);
    assert!(s.auto_gain && s.idle_skip && !s.original_sound);
}

#[test]
fn strong_without_model_reports_fallback() {
    let e = Engine::new(&Settings { noise: NoiseProfile::Strong, ..Settings::default() }, 48000).expect("engine");
    let eff = e.stats().effective_noise;
    #[cfg(feature = "dfn-core")]
    assert_eq!(eff, NoiseProfile::StrongStd);
    // the shipped build: Strong is RNNoise at full strength and reports itself as Strong (it is not a fallback)
    #[cfg(not(feature = "dfn-core"))]
    assert_eq!(eff, NoiseProfile::Strong);
}

/// In-page Strong (FastEnhancer B + S) against Light (RNNoise): both remove steady hiss, a clean voice keeps its level in
/// either (within about 2 dB of each other), and Strong pays for its models with delay, which the engine reports truthfully.
#[cfg(not(feature = "dfn-core"))]
#[test]
fn in_page_strong_removes_hiss_keeps_a_voice_within_2_db_of_light_and_reports_its_larger_delay() {
    // 6 s of steady hiss at -45 dBFS, nothing else: both remove it
    let mut seed = 12345u32;
    let hiss: Vec<f32> = (0..48000 * 6).map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); ((seed >> 8) as f32 / 8388608.0 - 1.0) * 0.0097 }).collect();
    let noise_out = |p: NoiseProfile| { let mut e = Engine::new(&Settings { noise: p, ..Settings::default() }, 48000).expect("engine"); let o = run(&mut e, &hiss, 480); rms_dbfs(&o[48000 * 3..]) };
    let (off, light, strong) = (noise_out(NoiseProfile::Off), noise_out(NoiseProfile::Light), noise_out(NoiseProfile::Strong));
    println!("hiss out: off {off:.1}, light {light:.1}, strong {strong:.1}");
    assert!(light < off - 20.0 && strong < off - 20.0, "both must remove hiss: off {off} light {light} strong {strong}");

    // A clean synthetic voice (the models treat a noisy one as partly noise, see CLEAN_VOICE in the suite), told it is speech.
    let sp = speech(14.0, 48000, -25.0, 60.0, 77);
    let voice = |p: NoiseProfile| {
        cl_audio::testing::assume_speech(true);
        let mut e = Engine::new(&Settings { noise: p, ..Settings::default() }, 48000).expect("engine");
        let o = run(&mut e, &sp.samples, 480);
        cl_audio::testing::assume_speech(false);
        (active_level(&o, &sp, e.delay_samples(), 7.0, 14.0), e.delay_samples(), o)
    };
    let ((lv, ld, _), (sv, sd, so)) = (voice(NoiseProfile::Light), voice(NoiseProfile::Strong));
    println!("voice: light {lv:.1} dB (delay {ld}), strong {sv:.1} dB (delay {sd})");
    // The auto gain follows the level the model leaves, but only `lift_ratio` of the way up: the share of Strong's own
    // attenuation it does not make up grows with (1 - lift_ratio) (0.5 dB apart at full lift, 2.0 dB at half lift, measured).
    let tol = 2.0 + 2.0 * (1.0 - cl_audio::testing::auto_gain_rule().lift_ratio);
    assert!((lv - sv).abs() < tol, "a voice keeps its level: light {lv} strong {sv}");
    assert!(sd > ld + 2000 && sd < 4000, "Strong's models cost delay, and it is reported: light {ld}, strong {sd}");
    // the reported delay is the real one: the output lines up with the input near that lag. Only roughly here: the engine's
    // 80 Hz high-pass adds phase to a 125 Hz pulse train (measured: 41 samples); the stage's own unit test pins the delay to the sample.
    let x = &sp.samples[48000 * 6..48000 * 12];
    let y = &so[48000 * 6..];
    let (mut best, mut at) = (f64::MIN, 0usize);
    for lag in sd - 64..=sd + 64 { let c: f64 = x.iter().zip(&y[lag..lag + x.len()]).map(|(&a, &b)| a as f64 * b as f64).sum(); if c > best { best = c; at = lag; } }
    assert!(at.abs_diff(sd) <= 48, "reported delay {sd}, measured {at}");
}

#[cfg(feature = "dfn-core")]
#[test]
fn bad_model_bytes_are_an_error_not_a_panic() {
    let mut e = Engine::new(&Settings { noise: NoiseProfile::Strong, ..Settings::default() }, 48000).expect("engine");
    assert!(e.set_strong_model(vec![1, 2, 3]).is_err());
    assert_eq!(e.push(&[0.0; 960]).len(), 960); // old chain intact
}

/// The Strong watchdog (watchdog.rs) with the real models: a model that deletes a voice must not leave the engine deaf, and
/// loud broadband noise (a vacuum cleaner) must never trip it. Uses $CL_AUDIO_STRONG_MODEL when set (else the bundled standard model).
#[cfg(feature = "dfn-core")]
mod watchdog {
    use super::*;

    fn strong_engine() -> Engine {
        let mut e = engine(NoiseProfile::Strong, 48000);
        if let Ok(p) = std::env::var("CL_AUDIO_STRONG_MODEL") { e.set_strong_model(std::fs::read(p).expect("model file")).expect("model"); }
        e
    }

    #[test]
    fn shout_then_speech_is_not_deaf() {
        let normal = speech(15.0, 48000, -30.0, 40.0, 31);
        let shout = clipped(speech(3.0, 48000, -10.0, 40.0, 32));
        let after = speech(8.0, 48000, -30.0, 40.0, 33);
        let all = concat(&[normal, shout, after]);
        let mut e = strong_engine();
        let out = run(&mut e, &all.samples, 480);
        assert!(all_finite_unit(&out));
        let d = e.delay_samples();
        let before = active_level(&out, &all, d, 10.0, 15.0);
        let later = active_level(&out, &all, d, 20.0, 23.0);
        let s = e.stats();
        println!("before {before:.1} dBFS, after the shout {later:.1} dBFS, watchdog frames {}", s.watchdog_frames);
        assert!(later > -45.0, "engine went deaf after the shout: {later} dBFS");
        assert!((later - before).abs() < 8.0, "{later} vs {before}");
    }

    #[test]
    fn loud_broadband_noise_never_trips_it() {
        // 20 s of vacuum-like noise (broadband, lowpassed gauss, -20 dBFS) with speech over the middle 10 s
        let mut rng = Rng::new(7);
        let n = 48000 * 20;
        let mut lp = 0.0f32;
        let mut noise: Vec<f32> = (0..n).map(|_| { lp += 0.35 * (rng.gauss() - lp); lp }).collect();
        let r = rms_dbfs(&noise);
        let g = 10f32.powf((-20.0 - r) / 20.0);
        for v in noise.iter_mut() { *v *= g; }
        let sp = speech(10.0, 48000, -30.0, 40.0, 5);
        for (i, v) in sp.samples.iter().enumerate() { noise[48000 * 5 + i] += *v; }
        let mut e = strong_engine();
        let _ = run(&mut e, &noise[..48000 * 5], 480); // noise only first
        let st = e.stats();
        assert_eq!(st.watchdog_frames, 0, "tripped on broadband noise alone");
        let out = run(&mut e, &noise[48000 * 5..], 480);
        assert!(all_finite_unit(&out));
        println!("watchdog frames with noise + speech: {}", e.stats().watchdog_frames);
    }

    #[test]
    fn stats_start_at_zero_and_survive_a_rebuild() {
        let mut e = strong_engine();
        assert_eq!(e.stats().watchdog_frames, 0);
        e.device_changed(None);
        assert_eq!(e.stats().watchdog_frames, 0);
    }
}
