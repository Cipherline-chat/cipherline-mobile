#![allow(clippy::needless_range_loop, clippy::manual_memcpy)]
//! The synthesiser must be speech-like enough for the RNNoise VAD to fire on it; otherwise every other test is meaningless.
mod common;
use common::*;
use nnnoiseless::DenoiseState;

#[test]
fn rnnoise_vad_fires_on_synthetic_speech_and_not_on_noise() {
    let sp = speech(10.0, 48000, -25.0, 40.0, 7);
    let mut st = DenoiseState::new();
    let (mut out, mut hi, mut act, mut hi_quiet, mut quiet) = ([0f32; 480], 0, 0, 0, 0);
    for (fi, ch) in sp.samples.chunks(480).enumerate() {
        let inb: Vec<f32> = ch.iter().map(|v| v * 32768.0).collect();
        let p = st.process_frame(&mut out, &inb);
        if fi < 2 { continue; } // model start-up
        let a = sp.active[fi * 480..(fi + 1) * 480].iter().filter(|&&b| b).count() > 400;
        if a { act += 1; if p >= 0.9 { hi += 1; } } else { quiet += 1; if p >= 0.9 { hi_quiet += 1; } }
    }
    println!("speech frames {act}, VAD>=0.9 on {hi}; non-speech frames {quiet}, VAD>=0.9 on {hi_quiet}");
    assert!(act > 300);
    assert!(hi as f32 / act as f32 > 0.6, "VAD fires on only {hi}/{act} active frames");
    assert!(hi_quiet as f32 / (quiet as f32) < 0.15);
    // pure noise: VAD stays low
    let mut rng = Rng::new(3);
    let mut st = DenoiseState::new(); let mut fired = 0;
    for _ in 0..500 { let inb: Vec<f32> = (0..480).map(|_| rng.gauss() * 0.01 * 32768.0).collect(); if st.process_frame(&mut out, &inb) >= 0.9 { fired += 1; } }
    assert!(fired < 25, "VAD fired {fired}/500 on noise");
}

#[test]
fn synth_active_level_is_calibrated() {
    let sp = speech(6.0, 48000, -30.0, 40.0, 1);
    let (mut s, mut c) = (0f64, 0usize);
    for i in 0..sp.samples.len() { if sp.active[i] { s += (sp.samples[i] as f64).powi(2); c += 1; } }
    let l = dbfs_of_power(s / c as f64);
    assert!((l - -30.0).abs() < 0.6, "{l}");
}
