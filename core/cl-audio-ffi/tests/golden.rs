//! Golden vectors: the phone's native build of `cl-audio` against the DESKTOP engine.
//!
//! `tests/golden/*.f32` were produced by `tools/audio-golden/gen.mjs` from the checked-in `cl_audio.wasm` the desktop app ships
//! (sha256 in `tests/golden/MANIFEST.json`) on a fixed synthetic input (`input.f32`, 4 s at 48 kHz): Light / Off / gate / Strong, each
//! in 480-sample pushes. Here the same input goes through the native engine (and, for the Light configs, through the phone's in-place
//! C ABI) and the outputs are compared sample by sample. wasm and native are the same Rust source; they differ only where the
//! float maths does (SIMD128 / libm), so the match is stated as a tolerance, printed with every run.
mod common;
use cl_audio::{Engine, NoiseProfile, Settings};
use cl_audio_ffi::*;

fn f32s(b: &[u8]) -> Vec<f32> { b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() }
const INPUT: &[u8] = include_bytes!("golden/input.f32");
fn rms_db(x: &[f32]) -> f32 { common::rms_db(x) }

struct Case { name: &'static str, noise: NoiseProfile, auto: bool, gain: f32, assume: bool, gate: Option<f32>, golden: &'static [u8] }
fn cases() -> Vec<Case> {
    vec![
        Case { name: "light_auto_assume", noise: NoiseProfile::Light, auto: true, gain: 0.0, assume: true, gate: None, golden: include_bytes!("golden/light_auto_assume.f32") },
        Case { name: "light_auto_real_detector", noise: NoiseProfile::Light, auto: true, gain: 0.0, assume: false, gate: None, golden: include_bytes!("golden/light_auto_real_detector.f32") },
        Case { name: "off_manual_plus6", noise: NoiseProfile::Off, auto: false, gain: 6.0, assume: true, gate: None, golden: include_bytes!("golden/off_manual_plus6.f32") },
        Case { name: "light_auto_gate_m50", noise: NoiseProfile::Light, auto: true, gain: 0.0, assume: true, gate: Some(-50.0), golden: include_bytes!("golden/light_auto_gate_m50.f32") },
        Case { name: "strong_auto_assume", noise: NoiseProfile::Strong, auto: true, gain: 0.0, assume: true, gate: None, golden: include_bytes!("golden/strong_auto_assume.f32") },
    ]
}

struct Diff { max_abs: f32, rms_err_db: f32, level_diff_db: f32 }
fn diff(a: &[f32], b: &[f32]) -> Diff {
    assert_eq!(a.len(), b.len());
    let max_abs = a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f32::max);
    let e: Vec<f32> = a.iter().zip(b).map(|(x, y)| x - y).collect();
    Diff { max_abs, rms_err_db: rms_db(&e), level_diff_db: (rms_db(a) - rms_db(b)).abs() }
}

fn run_engine(c: &Case, input: &[f32]) -> Vec<f32> {
    cl_audio::testing::assume_speech(c.assume);
    let s = Settings { noise: c.noise, auto_gain: c.auto, manual_gain_db: c.gain, original_sound: false, idle_skip: true };
    let mut e = Engine::new(&s, 48_000).expect("engine");
    e.set_gate_threshold_dbfs(c.gate);
    let mut out = Vec::with_capacity(input.len());
    for ch in input.chunks_exact(480) { e.push_into(ch, &mut out); }
    out
}

#[test]
fn the_golden_files_belong_to_the_shipped_desktop_wasm() {
    let m = include_str!("golden/MANIFEST.json");
    assert!(m.contains("9e679cbd9a8bf21b557a27220808c81356ae811a90ac21bd370762998206977a"), "manifest names the desktop wasm sha256 (apps/desktop/src/audio/engine/cl_audio.wasm.json)");
    assert_eq!(INPUT.len(), 192_000 * 4);
    for c in cases() { assert_eq!(c.golden.len(), INPUT.len(), "{}", c.name); }
}

#[test]
fn native_engine_reproduces_the_desktop_engine_output() {
    let input = f32s(INPUT);
    for c in cases() {
        let want = f32s(c.golden);
        let got = run_engine(&c, &input);
        let d = diff(&got, &want);
        println!("GOLDEN {:<26} max |diff| {:.3e} ({:.1} dBFS rms error vs output {:.1} dBFS)  level diff {:.4} dB", c.name, d.max_abs, d.rms_err_db, rms_db(&want), d.level_diff_db);
        // Stated tolerance: the same Rust source, so wasm (SIMD128, its own libm) and native agree to float noise; anything audible (> -60 dBFS
        // error relative to a -20 dBFS output, or a level that moved by more than 0.05 dB) fails.
        let tol_abs = if c.noise == NoiseProfile::Strong { 2e-3 } else { 1e-3 };
        assert!(d.max_abs < tol_abs, "{}: max |diff| {:.3e} over {:.0e}", c.name, d.max_abs, tol_abs);
        assert!(d.level_diff_db < 0.05, "{}: output level differs by {:.3} dB", c.name, d.level_diff_db);
    }
}

#[test]
fn the_phones_in_place_c_abi_gives_the_same_samples_for_light_and_off() {
    let input = f32s(INPUT);
    for c in cases().into_iter().filter(|c| c.noise != NoiseProfile::Strong) {
        cl_audio::testing::assume_speech(c.assume);
        let want = f32s(c.golden);
        let ctx = cla_new(48_000);
        assert_eq!(unsafe { cla_set_settings(ctx, if c.noise == NoiseProfile::Off { 0 } else { 1 }, c.auto as u32, c.gain, 0, 1) }, 1);
        if let Some(g) = c.gate { unsafe { cla_set_gate(ctx, 1, g) }; }
        let mut x = input.clone();
        for ch in x.chunks_exact_mut(480) { assert_eq!(unsafe { cla_process_48k(ctx, ch.as_mut_ptr(), 480) }, OK); }
        let d = diff(&x, &want);
        println!("GOLDEN-FFI {:<22} max |diff| {:.3e}  level diff {:.4} dB", c.name, d.max_abs, d.level_diff_db);
        assert!(d.max_abs < 1e-3 && d.level_diff_db < 0.05, "{}", c.name);
        unsafe { cla_free(ctx) };
    }
}
