//! Real-time C ABI around [`cl_audio::Engine`] for the phone's capture hook.
//!
//! Why not UniFFI: the capture hook runs every 10 ms on a platform audio thread. UniFFI marshals each call
//! (allocation + copy of the buffer, a lock on its handle map); this ABI takes a raw pointer and works in place.
//!
//! # Threading
//! One `Ctx` is shared by the audio thread (`cla_process_*`) and control threads (`cla_set_settings`,
//! `cla_device_changed`, `cla_stats`, ...). The audio thread only ever `try_lock`s: when a control call holds
//! the lock (a settings rebuild takes a few ms) that 10 ms frame is passed through untouched and counted in
//! the busy counter, so the audio thread never blocks. Control calls may allocate: never call them from the audio thread.
//!
//! # Contract of `cla_process_48k*`
//! * `samples` points at `n` mono f32, `n` a non-zero multiple of 480 (10 ms at 48 kHz). In place.
//! * The context must have been created for 48000 Hz. Anything else (null, bad `n`, other rate, panic, busy lock)
//!   leaves the audio untouched and returns a non-zero status. It never panics across the boundary.
//! * After construction and the first call, processing performs no heap allocation (asserted in tests).
//!   The first call with a given `n` may grow two scratch buffers once.
#![allow(clippy::missing_safety_doc)]

use cl_audio::{Engine, NoiseProfile, Settings};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

// JNI entry points: Android needs them; hosts compile them so the unit tests can drive them through a fake JNIEnv.
// iOS has no JVM, so they are left out there.
#[cfg(not(target_os = "ios"))]
pub mod jni_shims;
pub mod strong;
mod hook_rate;
pub mod share_mix;
pub use share_mix::ShareMix;
use strong::StrongHost;

/// One 10 ms frame at 48 kHz.
pub const FRAME: usize = 480;
/// Number of u32 words `cla_stats` writes.
pub const STATS_WORDS: usize = 28;
/// FloatS16 full scale: libwebrtc's AudioBuffer (what LiveKit Android hands the capture hook) holds samples as
/// floats in the int16 range, NOT in [-1, 1].
pub const S16_SCALE: f32 = 32768.0;

/// Status codes returned by `cla_process_48k*`.
pub const OK: i32 = 0;
pub const BYPASS_ARGS: i32 = 1; // null / n not a non-zero multiple of 480
pub const BYPASS_RATE: i32 = 2; // context is not a 48 kHz context
pub const BYPASS_BUSY: i32 = 3; // control call in progress
pub const BYPASS_FAILED: i32 = 4; // engine panicked / produced the wrong length (audio untouched)

#[derive(Default, Clone, Copy)]
struct Counters { processed: u64, bypass_args: u64, bypass_rate: u64, bypass_failed: u64, panics: u64, foreign_rate_calls: u64 }

struct Inner {
    eng: Engine,
    /// What the app asked for (`noise` may be Strong: `eng` then runs Light and `strong` runs the real thing, see strong.rs).
    settings: Settings,
    /// The manual noise gate (threshold dBFS of the raw mic level), None = off (the default).
    gate: Option<f32>,
    strong: Option<StrongHost>,
    /// resamplers for a hook that runs at 16 / 24 / 32 kHz instead of 48 kHz (prepared by `cla_prepare_rate`)
    rate_ad: Option<hook_rate::RateAdapter>,
    inb: Vec<f32>,
    outb: Vec<f32>,
    tmp: Vec<f32>,
    /// set after a panic inside the engine: pass through until a control call rebuilds it
    failed: bool,
    c: Counters,
}

/// `level` holds the f32 bits of the latest processed 10 ms block's output level in dBFS, readable without the lock.
pub struct Ctx { rate: u32, busy: AtomicU64, level: AtomicU32, gate_open: AtomicBool, inner: Mutex<Inner> }

fn lock_ctl(c: &Ctx) -> std::sync::MutexGuard<'_, Inner> { c.inner.lock().unwrap_or_else(|e| e.into_inner()) }

pub fn noise_from(n: u32) -> NoiseProfile { match n { 0 => NoiseProfile::Off, 2 => NoiseProfile::Strong, 3 => NoiseProfile::StrongStd, _ => NoiseProfile::Light } }
pub fn noise_to(n: NoiseProfile) -> u32 { match n { NoiseProfile::Off => 0, NoiseProfile::Light => 1, NoiseProfile::Strong => 2, NoiseProfile::StrongStd => 3 } }

/// Desktop's slider law (apps/desktop/src/utils/micGainLaw.ts): gain = (percent / 100) ^ 1.25, so 200 % is +7.53 dB and 50 % is -7.53 dB.
pub const MIC_GAIN_EXPONENT: f32 = 1.25;

/// Mic-volume percent (the Voice settings slider, 0..200, 100 = unity) to manual gain in dB, clamped to the engine's +-40 dB.
pub fn gain_db_from_percent(pct: f32) -> f32 {
    if !pct.is_finite() { return 0.0; }
    if pct <= 0.0 { return -40.0; }
    (20.0 * MIC_GAIN_EXPONENT * (pct / 100.0).log10()).clamp(-40.0, 40.0)
}

/// Build a context for input at `sample_rate` Hz with default settings (Light, auto gain, idle skip). Null on failure.
/// Allocates and warms the models up: call off the audio thread.
#[no_mangle]
pub extern "C" fn cla_new(sample_rate: u32) -> *mut Ctx {
    catch_unwind(|| {
        let settings = Settings::default();
        match Engine::new(&settings, sample_rate) {
            Ok(eng) => {
                // pre-size the scratch buffers for the usual 10 ms call so even the first live call does not allocate
                let inner = Inner { eng, settings, gate: None, strong: None, rate_ad: None, inb: Vec::with_capacity(FRAME * 8), outb: Vec::with_capacity(FRAME * 16), tmp: Vec::with_capacity(FRAME * 4), failed: false, c: Counters::default() };
                Box::into_raw(Box::new(Ctx { rate: sample_rate, busy: AtomicU64::new(0), level: AtomicU32::new((-120.0f32).to_bits()), gate_open: AtomicBool::new(true), inner: Mutex::new(inner) }))
            }
            Err(_) => std::ptr::null_mut(),
        }
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Destroy a context from `cla_new`. Null is a no-op. The audio thread must have stopped calling first.
#[no_mangle]
pub unsafe extern "C" fn cla_free(ctx: *mut Ctx) {
    if !ctx.is_null() { let _ = catch_unwind(AssertUnwindSafe(|| drop(Box::from_raw(ctx)))); }
}

/// One or more 10 ms frames at 48 kHz: `g.inb` (scaled to [-1, 1]) -> `g.outb`, through Strong (with Light beside it) or the plain engine.
fn run_core(g: &mut Inner, n: usize) -> bool {
    g.outb.clear();
    if let Some(h) = g.strong.as_mut() {
        // Strong: Light runs here beside the worker, frame by frame (strong.rs)
        g.outb.resize(n, 0.0);
        for (mic, out) in g.inb.chunks_exact(FRAME).zip(g.outb.chunks_exact_mut(FRAME)) {
            g.tmp.clear();
            g.eng.push_into(mic, &mut g.tmp);
            if g.tmp.len() != FRAME { return false; }
            h.step(mic, &g.tmp, out);
        }
        true
    } else {
        g.eng.push_into(&g.inb, &mut g.outb);
        g.outb.len() == n
    }
}

fn process_impl(ctx: *mut Ctx, samples: *mut f32, n: u32, scale: f32) -> i32 {
    // SAFETY: caller contract (see module docs): ctx is null or live; samples points at n f32.
    let Some(c) = (unsafe { ctx.as_ref() }) else { return BYPASS_ARGS };
    let n = n as usize;
    let native = n != 0 && n % FRAME == 0;
    if samples.is_null() || n == 0 {
        if let Ok(mut g) = c.inner.try_lock() { g.c.bypass_args += 1; }
        return BYPASS_ARGS;
    }
    let mut g = match c.inner.try_lock() {
        Ok(g) => g,
        Err(std::sync::TryLockError::Poisoned(p)) => p.into_inner(),
        Err(std::sync::TryLockError::WouldBlock) => { c.busy.fetch_add(1, Ordering::Relaxed); return BYPASS_BUSY }
    };
    // a hook that runs at 16 / 24 / 32 kHz hands one 10 ms frame of n = rate / 100 floats: only when `cla_prepare_rate` made its resamplers
    let adapted = !native && g.rate_ad.as_ref().map_or(false, |a| a.n == n);
    if !native && !adapted { g.c.bypass_args += 1; return BYPASS_ARGS; }
    if c.rate != 48_000 { g.c.bypass_rate += 1; return BYPASS_RATE; }
    if g.failed { g.c.bypass_failed += 1; return BYPASS_FAILED; }
    // SAFETY: n f32 at `samples`, exclusively ours for the duration of the call (caller contract).
    let buf = unsafe { std::slice::from_raw_parts_mut(samples, n) };
    let g = &mut *g;
    let r = catch_unwind(AssertUnwindSafe(|| {
        g.inb.clear();
        if adapted {
            // n floats at the hook rate -> 480 at 48 kHz (unit scale)
            let k = 1.0 / scale;
            match g.rate_ad.as_mut() { Some(a) => { a.up(buf, k, &mut g.inb); } None => return false }
            run_core(g, FRAME) && g.rate_ad.as_mut().map_or(false, |a| a.down(&g.outb, buf, scale))
        } else {
            if scale == 1.0 { g.inb.extend_from_slice(buf); } else { let k = 1.0 / scale; g.inb.extend(buf.iter().map(|v| v * k)); }
            run_core(g, n)
        }
    }));
    match r {
        Ok(true) => {
            if !adapted {
                if scale == 1.0 { buf.copy_from_slice(&g.outb); }
                else {
                    let hi = scale - 1.0; // int16 full scale: do not exceed +32767
                    for (d, s) in buf.iter_mut().zip(g.outb.iter()) { *d = (s * scale).clamp(-scale, hi); }
                }
            }
            g.c.processed += 1;
            // output level of this block (cheap: one pass over <= a few hundred samples), for the in-call mic meter
            let ss: f32 = buf.iter().map(|v| v * v).sum::<f32>() / n as f32;
            let db = if ss > 0.0 { 10.0 * ss.log10() - 20.0 * scale.log10() } else { -120.0 };
            c.level.store(db.max(-120.0).to_bits(), Ordering::Relaxed);
            c.gate_open.store(g.eng.gate_open(), Ordering::Relaxed);
            OK
        }
        Ok(false) => { g.c.bypass_failed += 1; BYPASS_FAILED }   // buf untouched (we only wrote it on success)
        Err(_) => { g.c.panics += 1; g.c.bypass_failed += 1; g.failed = true; BYPASS_FAILED }
    }
}

/// Make a hook that runs at `rate` Hz (16000 / 24000 / 32000: libwebrtc's APM drops to 32 kHz while software AEC / NS run and to 16 kHz for a
/// 16 kHz microphone) processable: its 10 ms frames (`rate / 100` floats) are resampled to 48 kHz, run through the same engine, and resampled
/// back, in place. 48000 (or anything unsupported) clears it. Allocates: control thread, BEFORE the first frame of that rate (until then those
/// frames are passed through untouched with status 1). Returns 1 when `rate` frames will be processed, else 0.
#[no_mangle]
pub unsafe extern "C" fn cla_prepare_rate(ctx: *mut Ctx, rate: u32) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(c) = ctx.as_ref() else { return 0 };
        let mut g = lock_ctl(c);
        if rate == 48_000 { g.rate_ad = None; return 1; }
        match hook_rate::RateAdapter::new(rate) { Some(a) => { g.rate_ad = Some(a); 1 } None => { g.rate_ad = None; 0 } }
    }))
    .unwrap_or(0)
}

/// Process `n` mono f32 samples in [-1, 1] at 48 kHz in place. `n` must be a non-zero multiple of 480.
/// Returns 0 when processed, else a bypass code (1 args, 2 rate, 3 busy, 4 engine failure) with the audio untouched.
#[no_mangle]
pub unsafe extern "C" fn cla_process_48k(ctx: *mut Ctx, samples: *mut f32, n: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| process_impl(ctx, samples, n, 1.0))).unwrap_or(BYPASS_FAILED)
}

/// Like `cla_process_48k` for FloatS16 samples (full scale = +-32768), the format libwebrtc's AudioBuffer uses and
/// therefore what LiveKit Android's `AudioProcessorInterface.processAudio` buffer holds. Scales to [-1, 1] for the
/// engine and back (clamped to +-32768 / 32767).
#[no_mangle]
pub unsafe extern "C" fn cla_process_48k_s16(ctx: *mut Ctx, samples: *mut f32, n: u32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| process_impl(ctx, samples, n, S16_SCALE))).unwrap_or(BYPASS_FAILED)
}

/// Record that the platform hook skipped the engine (e.g. the hook runs at a rate other than 48 kHz).
/// `reason`: 2 = foreign sample rate, anything else = other. Shown in `cla_stats`. Cheap, audio-thread safe.
#[no_mangle]
pub unsafe extern "C" fn cla_note_bypass(ctx: *mut Ctx, reason: u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(c) = ctx.as_ref() { if let Ok(mut g) = c.inner.try_lock() { if reason == 2 { g.c.foreign_rate_calls += 1 } else { g.c.bypass_args += 1 } } }
    }));
}

/// Replace the settings. `noise`: 0 Off, 1 Light (RNNoise), 2/3 Strong (FastEnhancer B+S on a worker thread, Light as the
/// frame-by-frame fallback: strong.rs; adds `cla_strong_delay_samples()` of delay). Booleans are 0/1.
/// May allocate and take a few ms (chain rebuild; the learned device gain is kept): control thread only.
/// Returns 1 on success, 0 on failure (the old settings stay). Also clears a failed state by rebuilding the engine.
#[no_mangle]
pub unsafe extern "C" fn cla_set_settings(ctx: *mut Ctx, noise: u32, auto_gain: u32, manual_gain_db: f32, original_sound: u32, idle_skip: u32) -> u32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(c) = ctx.as_ref() else { return 0 };
        let s = Settings { noise: noise_from(noise), auto_gain: auto_gain != 0, manual_gain_db: if manual_gain_db.is_finite() { manual_gain_db } else { 0.0 }, original_sound: original_sound != 0, idle_skip: idle_skip != 0 };
        let strong = matches!(s.noise, NoiseProfile::Strong | NoiseProfile::StrongStd);
        let ls = if strong { strong::light_of(&s) } else { s };
        let mut g = lock_ctl(c);
        let ok = if g.failed {
            let gain = g.eng.device_gain_db();
            match Engine::new(&ls, c.rate) { Ok(mut e) => { e.set_initial_device_gain_db(gain); e.set_gate_threshold_dbfs(g.gate); g.eng = e; g.failed = false; true } Err(_) => false }
        } else { g.eng.set_settings(&ls).is_ok() };
        if !ok { return 0; }
        g.settings = s;
        // Strong host: start it when Strong is asked for (the worker builds its engine itself), tell it, or stop it
        if strong {
            let now = Settings { noise: NoiseProfile::Strong, ..s };
            // a failed worker is restarted by the next settings change
            if g.strong.as_ref().map_or(false, |h| h.failed()) { if let Some(h) = g.strong.take() { h.stop(); } }
            match g.strong.as_ref() {
                Some(h) => h.set_settings(now),
                None => { let (gate, gain, d) = (g.gate, g.eng.device_gain_db(), g.eng.delay_samples()); g.strong = Some(StrongHost::start(now, gate, Some(gain), d)); }
            }
        } else if let Some(h) = g.strong.take() { h.stop(); }
        1
    }))
    .unwrap_or(0)
}

/// Manual noise gate (desktop `voiceGateManual` / `voiceGateManualDb`): `enabled != 0` silences the output while the raw mic
/// level (RMS per 10 ms, dBFS, after an 80 Hz high-pass) stays under `threshold_db` (clamped -100..0; the app uses -80..-20,
/// default -55); `enabled == 0` removes the gate (the default). 30 frames hold, 3 dB hysteresis, 3 ms attack, 80 ms release.
/// Control thread only.
#[no_mangle]
pub unsafe extern "C" fn cla_set_gate(ctx: *mut Ctx, enabled: u32, threshold_db: f32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let Some(c) = ctx.as_ref() else { return };
        let t = if enabled != 0 && threshold_db.is_finite() { Some(threshold_db) } else { None };
        let mut g = lock_ctl(c);
        g.gate = t;
        g.eng.set_gate_threshold_dbfs(t);
        if let Some(h) = g.strong.as_ref() { h.set_gate(t); }
        if t.is_none() { c.gate_open.store(true, Ordering::Relaxed); }
    }));
}

/// 1 while audio passes, 0 while the manual gate holds the output silent (1 when the gate is off). Lock-free.
#[no_mangle]
pub unsafe extern "C" fn cla_gate_open(ctx: *mut Ctx) -> u32 { ctx.as_ref().map(|c| c.gate_open.load(Ordering::Relaxed) as u32).unwrap_or(1) }

/// TEST RIGS ONLY (the Android debug self-test, the golden test): treat every frame the CALLING thread's engines process as speech. The synthetic
/// "voice" such rigs use is, rightly, not a person to the speech detector. Per thread (the Strong worker is another thread); the apps never call it.
#[no_mangle]
pub extern "C" fn cla_test_assume_speech(on: u32) { cl_audio::testing::assume_speech(on != 0); }

/// Delay Strong adds on top of Light (samples at 48 kHz): the FastEnhancer models' look-ahead plus the hand-off frames.
#[no_mangle]
pub extern "C" fn cla_strong_delay_samples() -> u32 { StrongHost::delay_samples() as u32 }

/// The capture device (microphone / route) changed: relearn level and AGC. `has_gain != 0` starts from `gain_db`
/// (the remembered gain for the NEW device), else 0 dB. Control thread only.
#[no_mangle]
pub unsafe extern "C" fn cla_device_changed(ctx: *mut Ctx, has_gain: u32, gain_db: f32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(c) = ctx.as_ref() {
            let v = if has_gain != 0 { Some(gain_db) } else { None };
            let mut g = lock_ctl(c);
            g.eng.device_changed(v);
            if let Some(h) = g.strong.as_ref() { h.device_changed(v); }
        }
    }));
}

/// Start from a persisted per-device gain (dB), right after `cla_new`. Non-finite values are ignored.
#[no_mangle]
pub unsafe extern "C" fn cla_set_initial_device_gain_db(ctx: *mut Ctx, db: f32) {
    let _ = catch_unwind(AssertUnwindSafe(|| { if let Some(c) = ctx.as_ref() { let mut g = lock_ctl(c); g.eng.set_initial_device_gain_db(db); if db.is_finite() { if let Some(h) = g.strong.as_ref() { h.set_initial_gain(db); } } } }));
}

/// The learned device gain in dB: persist it per input device.
#[no_mangle]
pub unsafe extern "C" fn cla_device_gain_db(ctx: *mut Ctx) -> f32 {
    catch_unwind(AssertUnwindSafe(|| ctx.as_ref().map(|c| lock_ctl(c).eng.device_gain_db()).unwrap_or(0.0))).unwrap_or(0.0)
}

/// Output level of the latest processed 10 ms block in dBFS (-120 = silence / nothing yet). Lock-free: safe on any thread.
#[no_mangle]
pub unsafe extern "C" fn cla_level_db(ctx: *mut Ctx) -> f32 { ctx.as_ref().map(|c| f32::from_bits(c.level.load(Ordering::Relaxed))).unwrap_or(-120.0) }

/// Mic-volume percent (0..200, 100 = unity) to dB for `cla_set_settings`' `manual_gain_db`.
#[no_mangle]
pub extern "C" fn cla_gain_db_from_percent(pct: f32) -> f32 { gain_db_from_percent(pct) }

fn write_stats(g: &Inner, busy: u64, level: f32, gate_open: bool, out: *mut u32) {
    let (s, delay, c, failed) = (&g.eng.stats(), g.eng.delay_samples(), &g.c, g.failed);
    let sat = |v: u64| v.min(u32::MAX as u64) as u32;
    let w: [u32; STATS_WORDS] = [
        sat(s.frames), sat(s.bad_samples), sat(s.clamped), sat(s.resets), sat(s.idle_frames), sat(s.input_clip_count),
        s.muted_at_device as u32, noise_to(s.effective_noise),
        s.input_level_dbfs.to_bits(), s.device_gain_db.to_bits(), s.last_speech_prob.to_bits(), delay as u32,
        sat(c.processed), sat(c.bypass_args), sat(c.bypass_rate + c.foreign_rate_calls), sat(busy), sat(c.bypass_failed), sat(c.panics), failed as u32, level.to_bits(),
        g.strong.as_ref().map_or(strong::STATE_OFF, |h| h.state()),
        g.strong.as_ref().map_or(0, |h| sat(h.played_native)), g.strong.as_ref().map_or(0, |h| sat(h.played_light)), g.strong.as_ref().map_or(0, |h| sat(h.late)),
        g.strong.as_ref().map_or(0, |h| h.pauses()), gate_open as u32,
        g.gate.is_some() as u32, if g.strong.is_some() { StrongHost::delay_samples() as u32 } else { delay as u32 },
    ];
    // SAFETY: caller guarantees `out` points at STATS_WORDS writable, 4-byte-aligned u32 words.
    unsafe { std::ptr::copy_nonoverlapping(w.as_ptr(), out, STATS_WORDS); }
}

/// Diagnostics as `STATS_WORDS` (20) u32 words. f32 values are bit patterns (`Float.fromBits`):
/// 0 frames, 1 bad_samples, 2 clamped, 3 resets, 4 idle_frames, 5 input_clip_count, 6 muted_at_device,
/// 7 effective_noise (0 off, 1 light, 2 strong), 8 input_level_dbfs(f32), 9 device_gain_db(f32), 10 last_speech_prob(f32),
/// 11 delay_samples, 12 calls processed, 13 bypass: bad args / hook skipped, 14 bypass: not 48 kHz,
/// 15 bypass: lock busy, 16 bypass: engine failure, 17 panics caught, 18 failed flag, 19 output level of the latest block (f32 dBFS),
/// 20 Strong state (0 off, 1 warming, 2 on, 3 paused to Light, 4 failed), 21 frames played from Strong, 22 frames played from Light while Strong
/// was requested, 23 Strong replies that were late, 24 Strong pauses so far, 25 manual gate open, 26 manual gate on, 27 total delay in samples.
#[no_mangle]
pub unsafe extern "C" fn cla_stats(ctx: *mut Ctx, out: *mut u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if out.is_null() { return; }
        if let Some(c) = ctx.as_ref() { let g = lock_ctl(c); write_stats(&g, c.busy.load(Ordering::Relaxed), f32::from_bits(c.level.load(Ordering::Relaxed)), c.gate_open.load(Ordering::Relaxed), out); }
    }));
}

// ── Share sound mixed in AFTER the voice processing (share_mix.rs) ────────────────────────────────────────────────────────────────

/// Words `cla_share_stats` writes: pushed samples, dropped (ring full), mixed frames, underruns, stale samples dropped, clipped frames.
pub const SHARE_STATS_WORDS: usize = 6;

/// A share-sound mixer. `prime_ms`: audio that must be waiting before mixing starts (0 on a producer that runs in step with the hook, e.g. Android; ~60 for
/// a bursty one, e.g. the iOS broadcast hand-off). NULL on failure. Control thread.
#[no_mangle]
pub extern "C" fn cla_share_new(prime_ms: u32) -> *mut ShareMix { catch_unwind(|| Box::into_raw(Box::new(ShareMix::new(prime_ms)))).unwrap_or(std::ptr::null_mut()) }

#[no_mangle]
pub unsafe extern "C" fn cla_share_free(m: *mut ShareMix) { if !m.is_null() { drop(Box::from_raw(m)); } }

/// Producer (one thread): append `n` mono int16 samples at `rate` Hz (8000..96000) of the shared app's sound. Never blocks, never allocates.
#[no_mangle]
pub unsafe extern "C" fn cla_share_push_s16(m: *mut ShareMix, samples: *const i16, n: u32, rate: u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| { if let (Some(m), false) = (m.as_ref(), samples.is_null()) { m.push_i16(std::slice::from_raw_parts(samples, n as usize), rate); } }));
}

/// Consumer (the capture hook, AFTER the engine / gate / EQ): add the share sound to the `n` FloatS16 samples at `hook_rate` Hz in `buf`.
/// Returns 1 when something was added, 0 when the frame was left exactly as it was. Never blocks, never allocates.
#[no_mangle]
pub unsafe extern "C" fn cla_share_mix_s16(m: *mut ShareMix, buf: *mut f32, n: u32, hook_rate: u32) -> u32 {
    catch_unwind(AssertUnwindSafe(|| match (m.as_ref(), buf.is_null()) { (Some(m), false) => m.mix_s16(std::slice::from_raw_parts_mut(buf, n as usize), hook_rate) as u32, _ => 0 })).unwrap_or(0)
}

/// Drop everything waiting (the share ended or restarted). Control thread.
#[no_mangle]
pub unsafe extern "C" fn cla_share_reset(m: *mut ShareMix) { if let Some(m) = m.as_ref() { m.reset(); } }

/// `SHARE_STATS_WORDS` u32 words (see above; saturating).
#[no_mangle]
pub unsafe extern "C" fn cla_share_stats(m: *mut ShareMix, out: *mut u32) {
    if let (Some(m), false) = (m.as_ref(), out.is_null()) {
        let s = m.stats(); let sat = |v: u64| v.min(u32::MAX as u64) as u32;
        let w = [sat(s.pushed), sat(s.dropped_full), sat(s.mixed_frames), sat(s.underruns), sat(s.stale_dropped), sat(s.clipped)];
        std::ptr::copy_nonoverlapping(w.as_ptr(), out, SHARE_STATS_WORDS);
    }
}
