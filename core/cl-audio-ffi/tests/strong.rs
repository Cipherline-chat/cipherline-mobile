//! Strong on the phone (src/strong.rs): worker thread + Light fallback, frame by frame. Own test binary: counting allocator
//! (audio-thread allocations only: the worker's start-up is allowed to allocate).
mod common;
use cl_audio_ffi::*;
use common::*;
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
thread_local! { static COUNT: Cell<bool> = const { Cell::new(false) }; }
fn bump() { COUNT.with(|c| if c.get() { ALLOCS.fetch_add(1, Ordering::Relaxed); }); }
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { bump(); System.alloc(l) }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { System.dealloc(p, l) }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { bump(); System.realloc(p, l, n) }
}
#[global_allocator]
static A: Counting = Counting;
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn st(c: *mut Ctx) -> [u32; STATS_WORDS] { let mut w = [0u32; STATS_WORDS]; unsafe { cla_stats(c, w.as_mut_ptr()) }; w }
fn f(w: u32) -> f32 { f32::from_bits(w) }
const STATE: usize = 20; const NATIVE: usize = 21; const LIGHT: usize = 22; const LATE: usize = 23; const PAUSES: usize = 24;

/// Feed `x` in 10 ms frames, paced to real time when `paced`. Returns the output.
fn run(c: *mut Ctx, x: &[f32], paced: bool) -> Vec<f32> { let mut out = x.to_vec(); run_in_place(c, &mut out, paced); out }
fn run_in_place(c: *mut Ctx, out: &mut [f32], paced: bool) {
    let t0 = Instant::now();
    for (i, ch) in out.chunks_mut(480).enumerate() {
        if ch.len() < 480 { break; }
        assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }, OK);
        if paced { let due = Duration::from_millis(10 * (i as u64 + 1)); if let Some(w) = due.checked_sub(t0.elapsed()) { std::thread::sleep(w); } }
    }
}
fn wait_ready(c: *mut Ctx) { let t = Instant::now(); while st(c)[STATE] == 1 && t.elapsed() < Duration::from_secs(20) { std::thread::sleep(Duration::from_millis(20)); } assert_ne!(st(c)[STATE], 1, "the Strong worker never came up"); }

fn strong_ctx() -> *mut Ctx {
    let c = cla_new(48_000);
    assert_eq!(unsafe { cla_set_settings(c, 2, 1, 0.0, 0, 1) }, 1);
    c
}

#[test]
fn strong_runs_on_a_worker_and_plays_its_frames() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cl_audio::testing::assume_speech(true); // synthetic voice: tell the detector it is a person (only affects this thread's Light engine)
    let c = strong_ctx();
    assert!(matches!(st(c)[STATE], 1 | 2), "warming (or already up on a fast machine) right after the request");
    wait_ready(c);
    let x = speech(12.0, -30.0, 7);
    let out = run(c, &x, true);
    let w = st(c);
    println!("strong state {} native {} light {} late {} pauses {} delay {}", w[STATE], w[NATIVE], w[LIGHT], w[LATE], w[PAUSES], w[27]);
    assert!(w[STATE] == 2 || w[STATE] == 3, "Strong is up (or paused to Light on an overloaded box), state {}", w[STATE]);
    assert_eq!(w[27] as usize, 3072 + 3 * 480, "reported delay");
    assert_eq!(cla_strong_delay_samples() as usize, 3072 + 3 * 480);
    assert!(w[NATIVE] > 200, "frames came from Strong: {}", w[NATIVE]);
    assert!(out.iter().all(|v| v.is_finite()));
    // FastEnhancer keeps SPEECH only, and a synthetic pulse-train "voice" is not speech to it: the output after the hand-off is (nearly) silence,
    // which is the Strong stage doing its job. What matters here is that the frames came from it and stayed finite.
    println!("Strong on a synthetic non-speech voice: output {:.1} dBFS (input -30)", rms_db(&out[48_000 * 8..]));
    assert_eq!(w[16], 0, "no engine failure");
    unsafe { cla_free(c) };
}

#[test]
fn an_overloaded_worker_falls_back_to_light_never_blocks_the_audio_thread_and_comes_back() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cl_audio::testing::assume_speech(true);
    let c = strong_ctx();
    wait_ready(c);
    // 7 s of audio pushed as fast as the CPU goes: the worker (~3 ms a frame) cannot keep up with a 0.2 ms audio thread, its input ring (2.5 s) fills
    let x = speech(7.0, -30.0, 8);
    let mut out = x.clone();
    let mut worst = Duration::ZERO;
    for ch in out.chunks_mut(480) { if ch.len() < 480 { break; } let t = Instant::now(); assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }, OK); worst = worst.max(t.elapsed()); }
    let w = st(c);
    println!("flood: state {} native {} light {} late {} pauses {} worst call {:?}", w[STATE], w[NATIVE], w[LIGHT], w[LATE], w[PAUSES], worst);
    assert!(w[LIGHT] > 0, "Light's frames covered the gap");
    assert!(w[STATE] == 3 && w[PAUSES] >= 1, "paused while the worker is behind: state {} pauses {}", w[STATE], w[PAUSES]);
    assert!(worst < Duration::from_millis(8), "the audio thread must never wait for the worker: worst call {worst:?}");
    assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.0 + 1e-3), "no NaN, no overs");
    assert!(rms_db(&out[48_000 * 4..]) > -45.0, "Light keeps the audio flowing while Strong cannot keep up: {}", rms_db(&out[48_000 * 4..]));
    // the call goes on at real-time pace: the worker drains, the hand-off starts over and Strong is back (after a fresh pre-roll)
    let before = w[NATIVE];
    let more = speech(12.0, -30.0, 9);
    let out2 = run(c, &more, true);
    let w2 = st(c);
    println!("after the stall, paced: state {} native {} (+{}) light {} late {} pauses {}", w2[STATE], w2[NATIVE], w2[NATIVE] - before, w2[LIGHT], w2[LATE], w2[PAUSES]);
    assert!(w2[STATE] == 2 || w2[STATE] == 3, "not failed for good, state {}", w2[STATE]);
    assert!(w2[NATIVE] > before + 100, "Strong came back after the stall: {} -> {}", before, w2[NATIVE]);
    assert!(out2.iter().all(|v| v.is_finite()));
    unsafe { cla_free(c) };
}

#[test]
fn the_audio_thread_does_not_allocate_while_strong_runs() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cl_audio::testing::assume_speech(true);
    let c = strong_ctx();
    wait_ready(c);
    let mut x = speech(8.0, -30.0, 9);
    let (warm, rest) = x.split_at_mut(48_000 * 3);
    run_in_place(c, warm, true);
    COUNT.with(|c| c.set(true));
    let before = ALLOCS.load(Ordering::Relaxed);
    run_in_place(c, rest, true);
    let n = ALLOCS.load(Ordering::Relaxed) - before;
    COUNT.with(|c| c.set(false));
    println!("{n} audio-thread allocations in 5 s of Strong");
    assert_eq!(n, 0);
    unsafe { cla_free(c) };
}

#[test]
fn leaving_strong_stops_the_worker_and_the_call_goes_on_as_light() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cl_audio::testing::assume_speech(true);
    let c = strong_ctx();
    wait_ready(c);
    let x = speech(6.0, -30.0, 10);
    run(c, &x[..48_000 * 3], true);
    assert_eq!(unsafe { cla_set_settings(c, 1, 1, 0.0, 0, 1) }, 1);
    assert_eq!(st(c)[STATE], 0, "no Strong host any more");
    let out = run(c, &x[48_000 * 3..], true);
    assert!(rms_db(&out[24_000..]) > -45.0 && out.iter().all(|v| v.is_finite()));
    assert_eq!(st(c)[7], 1, "effective noise is Light");
    unsafe { cla_free(c) };
}

#[test]
fn manual_gate_silences_quiet_audio_and_passes_speech() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    cl_audio::testing::assume_speech(true);
    let c = cla_new(48_000);
    assert_eq!(unsafe { cla_set_settings(c, 1, 0, 0.0, 0, 1) }, 1);
    assert_eq!(unsafe { cla_gate_open(c) }, 1, "no gate: open");
    unsafe { cla_set_gate(c, 1, -45.0) };
    assert_eq!(st(c)[26], 1);
    // room noise at -60 dBFS (under the gate) for 3 s, then speech at -25 dBFS for 3 s, then noise again
    let room = speech(3.0, -60.0, 11);
    let talk = speech(3.0, -25.0, 12);
    let o1 = run(c, &room, false);
    assert_eq!(unsafe { cla_gate_open(c) }, 0, "gate closed on room noise");
    let o2 = run(c, &talk, false);
    assert_eq!(unsafe { cla_gate_open(c) }, 1, "gate open on speech");
    let o3 = run(c, &room, false);
    println!("gate: noise {:.1} dBFS, speech {:.1} dBFS, noise again {:.1} dBFS", rms_db(&o1[48_000..]), rms_db(&o2[48_000..]), rms_db(&o3[48_000 * 2..]));
    assert!(rms_db(&o1[48_000..]) < -90.0, "closed gate = silence: {}", rms_db(&o1[48_000..]));
    assert!(rms_db(&o2[48_000..]) > -40.0, "speech passes");
    assert!(rms_db(&o3[48_000 * 2..]) < -90.0, "closed again");
    unsafe { cla_set_gate(c, 0, -45.0) };
    assert_eq!(st(c)[26], 0);
    assert_eq!(unsafe { cla_gate_open(c) }, 1);
    unsafe { cla_free(c) };
    let _ = f(0);
}

#[test]
fn strong_keeps_its_delay_with_manual_gain_and_the_gate_so_it_stays_aligned_with_light() {
    use cl_audio::{Engine, NoiseProfile, Settings};
    for (auto, gain) in [(true, 0.0f32), (false, 6.0), (false, -12.0)] {
        let e = Engine::new(&Settings { noise: NoiseProfile::Strong, auto_gain: auto, manual_gain_db: gain, original_sound: false, idle_skip: true }, 48_000).unwrap();
        assert_eq!(e.delay_samples(), 3072, "auto {auto} gain {gain}: the worker refuses an engine whose delay is not the one Light was aligned to");
    }
    let l = Engine::new(&Settings { noise: NoiseProfile::Light, ..Settings::default() }, 48_000).unwrap();
    assert_eq!(l.delay_samples(), 480);
}
