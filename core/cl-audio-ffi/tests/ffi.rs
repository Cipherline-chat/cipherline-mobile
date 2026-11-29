mod common;
use cl_audio::{Engine, NoiseProfile, Settings};
use cl_audio_ffi::*;
use common::*;

fn new_ctx(rate: u32) -> *mut Ctx { let c = cla_new(rate); assert!(!c.is_null()); c }
fn stats(c: *mut Ctx) -> [u32; STATS_WORDS] { let mut w = [0u32; STATS_WORDS]; unsafe { cla_stats(c, w.as_mut_ptr()) }; w }
fn f(w: u32) -> f32 { f32::from_bits(w) }

#[test]
fn in_place_processing_equals_engine_push_into() {
    let x = speech(6.0, -30.0, 1);
    for block in [480usize, 960, 4800] {
        let c = new_ctx(48_000);
        let mut e = Engine::new(&Settings::default(), 48_000).unwrap();
        let (mut a, mut want) = (x.clone(), Vec::new());
        for ch in a.chunks_mut(block) { if ch.len() == block { assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), block as u32) }, OK); } }
        for ch in x.chunks(block) { if ch.len() == block { e.push_into(ch, &mut want); } }
        assert_eq!(a[..want.len()], want[..], "block {block}: in-place result must be bit-identical to Engine::push_into");
        unsafe { cla_free(c) };
    }
}

#[test]
fn s16_variant_is_the_same_engine_at_a_different_scale() {
    let x = speech(4.0, -30.0, 2);
    let c = new_ctx(48_000);
    let mut e = Engine::new(&Settings::default(), 48_000).unwrap();
    let mut a: Vec<f32> = x.iter().map(|v| v * 32768.0).collect();
    let mut want = Vec::new();
    for ch in a.chunks_mut(480) { assert_eq!(unsafe { cla_process_48k_s16(c, ch.as_mut_ptr(), 480) }, OK); }
    for ch in x.chunks(480) { e.push_into(ch, &mut want); }
    let worst = a.iter().zip(&want).map(|(g, w)| (g / 32768.0 - w).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "worst difference {worst}");
    assert!(a.iter().all(|v| v.abs() <= 32768.0));
    // a loud input must not wrap: output is limited to int16 full scale
    let mut hot = vec![40000.0f32; 480];
    unsafe { cla_process_48k_s16(c, hot.as_mut_ptr(), 480) };
    assert!(hot.iter().all(|v| v.is_finite() && *v <= 32767.0 && *v >= -32768.0));
    unsafe { cla_free(c) };
}

#[test]
fn only_non_zero_multiples_of_480_are_processed() {
    let c = new_ctx(48_000);
    let src = speech(1.0, -30.0, 3);
    for n in [0usize, 1, 100, 479, 481, 959, 4801] {
        let mut b = src[..n.max(1)].to_vec();
        let st = unsafe { cla_process_48k(c, b.as_mut_ptr(), n as u32) };
        assert_eq!(st, BYPASS_ARGS, "n={n}");
        assert_eq!(b, src[..n.max(1)], "audio must be untouched when bypassed (n={n})");
    }
    for n in [480usize, 960, 4800] { let mut b = src[..n].to_vec(); assert_eq!(unsafe { cla_process_48k(c, b.as_mut_ptr(), n as u32) }, OK, "n={n}"); }
    assert_eq!(unsafe { cla_process_48k(c, std::ptr::null_mut(), 480) }, BYPASS_ARGS);
    assert_eq!(unsafe { cla_process_48k(std::ptr::null_mut(), src.clone().as_mut_ptr(), 480) }, BYPASS_ARGS);
    let w = stats(c);
    assert_eq!(w[12], 3, "three processed calls");
    assert!(w[13] >= 8, "bad-args bypasses counted, got {}", w[13]);
    unsafe { cla_free(c) };
}

#[test]
fn foreign_rate_context_bypasses_and_counts() {
    let c = new_ctx(16_000);
    let mut b = speech(0.01, -30.0, 4)[..480].to_vec(); let orig = b.clone();
    assert_eq!(unsafe { cla_process_48k(c, b.as_mut_ptr(), 480) }, BYPASS_RATE);
    assert_eq!(b, orig);
    unsafe { cla_note_bypass(c, 2) };
    assert_eq!(stats(c)[14], 2);
    unsafe { cla_free(c) };
}

#[test]
fn settings_original_sound_off_and_manual_gain() {
    let c = new_ctx(48_000);
    // original sound: bit-exact below full scale
    assert_eq!(unsafe { cla_set_settings(c, 1, 1, 0.0, 1, 1) }, 1);
    let x = speech(0.5, -20.0, 5);
    let mut y = x.clone();
    for ch in y.chunks_mut(480) { if ch.len() == 480 { unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }; } }
    assert_eq!(&y[..x.len() / 480 * 480], &x[..x.len() / 480 * 480]);
    // noise Off + manual +12 dB on a -40 dBFS tone: the level rises by about 12 dB (HPF/limiter barely touch a 1 kHz tone)
    assert_eq!(unsafe { cla_set_settings(c, 0, 0, 12.0, 0, 1) }, 1);
    assert_eq!(stats(c)[7], 0, "effective noise Off");
    let mut t = tone(3.0, 1000.0, -40.0);
    for ch in t.chunks_mut(480) { unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }; }
    let out_db = rms_db(&t[48_000..]);
    assert!((out_db - (-28.0)).abs() < 1.5, "manual +12 dB: expected about -28 dBFS, got {out_db}");
    // Strong falls back to Light in this build and the settings call still succeeds
    assert_eq!(unsafe { cla_set_settings(c, 2, 1, 0.0, 0, 1) }, 1);
    assert_eq!(stats(c)[7], 1);
    assert_eq!(unsafe { cla_set_settings(std::ptr::null_mut(), 1, 1, 0.0, 0, 1) }, 0);
    unsafe { cla_free(c) };
}

#[test]
fn gain_percent_mapping() {
    assert_eq!(gain_db_from_percent(100.0), 0.0);
    assert!((gain_db_from_percent(200.0) - 7.5257).abs() < 1e-3, "desktop law: (p/100)^1.25");
    assert!((gain_db_from_percent(50.0) + 7.5257).abs() < 1e-3);
    assert_eq!(gain_db_from_percent(0.0), -40.0);
    assert_eq!(gain_db_from_percent(f32::NAN), 0.0);
    assert_eq!(gain_db_from_percent(1e9), 40.0);
}

#[test]
fn device_gain_round_trip_and_device_change() {
    let c = new_ctx(48_000);
    unsafe { cla_set_initial_device_gain_db(c, 7.5) }; // the leveller's range is -12..+10 dB since the half-lift rule (2026-11-23)
    assert!((unsafe { cla_device_gain_db(c) } - 7.5).abs() < 0.01);
    unsafe { cla_set_initial_device_gain_db(c, f32::NAN) };
    assert!((unsafe { cla_device_gain_db(c) } - 7.5).abs() < 0.01, "NaN ignored");
    unsafe { cla_device_changed(c, 1, -3.0) };
    assert!((unsafe { cla_device_gain_db(c) } + 3.0).abs() < 0.01);
    unsafe { cla_device_changed(c, 0, 99.0) };
    assert!(unsafe { cla_device_gain_db(c) }.abs() < 0.01, "no remembered gain = 0 dB");
    // learned gain survives a settings rebuild
    unsafe { cla_set_initial_device_gain_db(c, 6.0); cla_set_settings(c, 0, 1, 0.0, 0, 1) };
    assert!((unsafe { cla_device_gain_db(c) } - 6.0).abs() < 0.5);
    // a quiet voice makes the leveller learn a positive gain
    cl_audio::testing::assume_speech(true); // the synthetic voice is not a person to the speech detector
    let c2 = new_ctx(48_000);
    let mut q = speech(12.0, -55.0, 6);
    for ch in q.chunks_mut(480) { unsafe { cla_process_48k(c2, ch.as_mut_ptr(), 480) }; }
    let learned = unsafe { cla_device_gain_db(c2) };
    assert!(learned > 3.0, "quiet mic should learn a clearly positive device gain, got {learned}");
    assert!(f(stats(c2)[9]) == learned);
    unsafe { cla_free(c); cla_free(c2) };
}

#[test]
fn garbage_input_is_safe_and_audio_recovers() {
    let c = new_ctx(48_000);
    let mut rng = Rng::new(9);
    let mut bad = vec![0.0f32; 480 * 10];
    for (i, v) in bad.iter_mut().enumerate() {
        *v = match i % 7 { 0 => f32::NAN, 1 => f32::INFINITY, 2 => f32::NEG_INFINITY, 3 => 1e30, 4 => -1e30, 5 => rng.next_f32() * 50.0, _ => 0.0 };
    }
    for ch in bad.chunks_mut(480) { assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }, OK); }
    assert!(bad.iter().all(|v| v.is_finite() && v.abs() <= 1.0), "output must be finite and limited");
    // same in the int16-scale entry point
    let mut bad16 = vec![f32::NAN; 480]; bad16[3] = f32::INFINITY; bad16[4] = 1e30;
    assert_eq!(unsafe { cla_process_48k_s16(c, bad16.as_mut_ptr(), 480) }, OK);
    assert!(bad16.iter().all(|v| v.is_finite() && v.abs() <= 32768.0));
    let w = stats(c);
    assert!(w[1] > 0, "bad samples counted");
    // normal audio afterwards is still processed
    let mut s = speech(3.0, -30.0, 7);
    for ch in s.chunks_mut(480) { assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }, OK); }
    let o = rms_db(&s[48_000..]);
    assert!(o > -45.0 && o < -5.0, "level after recovery {o}");
    assert_eq!(stats(c)[18], 0, "not in failed state");
    unsafe { cla_free(c) };
}

#[test]
fn null_and_double_safe() {
    unsafe {
        cla_free(std::ptr::null_mut());
        cla_stats(std::ptr::null_mut(), std::ptr::null_mut());
        cla_device_changed(std::ptr::null_mut(), 1, 1.0);
        cla_set_initial_device_gain_db(std::ptr::null_mut(), 1.0);
        cla_note_bypass(std::ptr::null_mut(), 2);
        assert_eq!(cla_device_gain_db(std::ptr::null_mut()), 0.0);
    }
    assert!(cla_new(1000).is_null(), "unsupported rate");
}

#[test]
fn concurrent_control_calls_never_block_or_corrupt_the_audio_thread() {
    let c = new_ctx(48_000) as usize;
    let ctl = std::thread::spawn(move || {
        let c = c as *mut Ctx;
        for i in 0..40 {
            unsafe { cla_set_settings(c, (i % 2) as u32, 1, 0.0, 0, 1); cla_device_changed(c, 1, 3.0); cla_device_gain_db(c); }
            let mut w = [0u32; STATS_WORDS]; unsafe { cla_stats(c, w.as_mut_ptr()) };
        }
    });
    let s = speech(8.0, -30.0, 8);
    let (mut ok, mut busy, mut i) = (0, 0, 0usize);
    let mut after_done = 0;
    // run at (accelerated) real-time cadence until the control thread is finished, then 100 more frames
    while after_done < 100 {
        let mut fr = s[(i % 800) * 480..(i % 800 + 1) * 480].to_vec();
        match unsafe { cla_process_48k(c as *mut Ctx, fr.as_mut_ptr(), 480) } { OK => ok += 1, BYPASS_BUSY => busy += 1, other => panic!("unexpected status {other}") }
        assert!(fr.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        i += 1;
        if ctl.is_finished() { after_done += 1; }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    ctl.join().unwrap();
    println!("processed {ok}, passed through while a control call held the lock {busy}");
    assert!(ok >= 100, "audio resumes after control calls (ok {ok}, busy {busy})");
    unsafe { cla_free(c as *mut Ctx) };
}

#[test]
fn stats_layout() {
    let c = new_ctx(48_000);
    let mut s = speech(2.0, -30.0, 10);
    for ch in s.chunks_mut(480) { unsafe { cla_process_48k(c, ch.as_mut_ptr(), 480) }; }
    let w = stats(c);
    assert_eq!(w[0], 200, "frames");
    assert_eq!(w[7], 1);
    assert!(f(w[8]) > -120.0 && f(w[8]) < 0.0);
    assert_eq!(w[11], 480, "RNNoise delay is one frame at 48 kHz (no resampler)");
    assert_eq!(w[12], 200);
    let _ = NoiseProfile::Light;
    unsafe { cla_free(c) };
}

/// Drive the JNI shim through a fake JNIEnv whose function table implements GetDirectBufferAddress/Capacity at
/// slots 230/231, so a wrong slot number or wrong arithmetic fails here (the real slots are exercised on a device).
#[test]
fn jni_shim_processes_a_direct_buffer_in_place() {
    use cl_audio_ffi::jni_shims::*;
    use std::ffi::c_void;
    struct Fake { addr: *mut c_void, bytes: i64 }
    static mut FAKE: Fake = Fake { addr: std::ptr::null_mut(), bytes: 0 };
    unsafe extern "system" fn get_addr(_e: *mut *const *const c_void, _b: *mut c_void) -> *mut c_void { (*std::ptr::addr_of!(FAKE)).addr }
    unsafe extern "system" fn get_cap(_e: *mut *const *const c_void, _b: *mut c_void) -> i64 { (*std::ptr::addr_of!(FAKE)).bytes }
    let mut table: Vec<*const c_void> = vec![std::ptr::null(); 240];
    table[230] = get_addr as *const c_void; table[231] = get_cap as *const c_void;
    let tptr: *const *const c_void = table.as_ptr();
    let mut env: *const *const c_void = tptr;
    let envp: *mut *const *const c_void = &mut env;
    let h = unsafe { Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nCreate(envp, std::ptr::null_mut(), 48_000) };
    assert!(h != 0);
    let x = speech(3.0, -30.0, 11);
    let mut via_jni: Vec<f32> = x.iter().map(|v| v * 32768.0).collect();
    let mut want = Vec::new(); let mut e = Engine::new(&Settings::default(), 48_000).unwrap();
    for ch in x.chunks(480) { e.push_into(ch, &mut want); }
    for ch in via_jni.chunks_mut(480) {
        unsafe { FAKE = Fake { addr: ch.as_mut_ptr() as *mut c_void, bytes: 480 * 4 } };
        let st = unsafe { Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nProcess(envp, std::ptr::null_mut(), h, 1usize as *mut c_void, 480, 1) };
        assert_eq!(st, 0);
    }
    let worst = via_jni.iter().zip(&want).map(|(g, w)| (g / 32768.0 - w).abs()).fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "{worst}");
    // capacity smaller than the claimed count is refused, audio untouched
    let mut small = vec![0.5f32; 480];
    unsafe { FAKE = Fake { addr: small.as_mut_ptr() as *mut c_void, bytes: 100 * 4 } };
    assert_eq!(unsafe { Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nProcess(envp, std::ptr::null_mut(), h, 1usize as *mut c_void, 480, 1) }, BYPASS_ARGS);
    assert!(small.iter().all(|v| *v == 0.5));
    unsafe { Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nFree(envp, std::ptr::null_mut(), h) };
}

// ---- hooks at 16 / 32 kHz (libwebrtc's APM drops to 32 kHz while software AEC / NS run, 16 kHz for a 16 kHz mic) ----
fn decimate(x: &[f32], from: usize, to: usize) -> Vec<f32> {
    // test-only band-limited resample of the 48 kHz synthetic speech: linear interpolation after a 2-tap box is plenty for a level test
    (0..x.len() * to / from).map(|i| { let p = i as f64 * from as f64 / to as f64; let (a, fr) = (p as usize, p.fract() as f32); x[a] * (1.0 - fr) + x[(a + 1).min(x.len() - 1)] * fr }).collect()
}

#[test]
fn a_32_or_16_khz_hook_is_refused_until_prepared_then_processed_in_place() {
    for rate in [32_000usize, 16_000] {
        let n = rate / 100;
        let c = new_ctx(48_000);
        cl_audio::testing::assume_speech(true);
        let x = decimate(&speech(8.0, -45.0, 21), 48_000, rate);
        // reference: the same voice through a 48 kHz hook
        let r48 = new_ctx(48_000);
        let mut z = speech(8.0, -45.0, 21);
        for ch in z.chunks_mut(480) { if ch.len() == 480 { unsafe { cla_process_48k(r48, ch.as_mut_ptr(), 480) }; } }
        let want = rms_db(&z[48_000 * 5..]);
        unsafe { cla_free(r48) };
        let mut probe = x[..n].to_vec();
        assert_eq!(unsafe { cla_process_48k(c, probe.as_mut_ptr(), n as u32) }, BYPASS_ARGS, "{rate}: not prepared -> refused");
        assert_eq!(probe, x[..n], "audio untouched");
        assert_eq!(unsafe { cla_prepare_rate(c, rate as u32) }, 1);
        assert_eq!(unsafe { cla_prepare_rate(c, 22_050) }, 0, "10 ms must be a whole number of samples");
        assert_eq!(unsafe { cla_prepare_rate(c, rate as u32) }, 1);
        let mut y = x.clone();
        for ch in y.chunks_mut(n) { if ch.len() == n { assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), n as u32) }, OK); } }
        assert!(y.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        // the engine acted: a -45 dBFS voice is levelled up (auto gain), like at 48 kHz
        let (i, o) = (rms_db(&x[rate * 5..]), rms_db(&y[rate * 5..]));
        println!("hook {rate} Hz: in {i:.1} dBFS -> out {o:.1} dBFS (the 48 kHz hook gives {want:.1})");
        assert!(o > i + 4.0 && o < -10.0, "{rate}: levelled, not blown up ({i:.1} -> {o:.1})");
        assert!((o - want).abs() < 2.5, "{rate}: same loudness as the 48 kHz hook ({o:.1} vs {want:.1})");
        unsafe { cla_free(c) };
    }
}

#[test]
fn the_rate_round_trip_keeps_a_tone_intact_in_the_original_sound_bypass() {
    // original sound = the engine does nothing, so what comes out is only the two resamplers: a 1 kHz tone must keep its level
    for rate in [32_000usize, 16_000] {
        let n = rate / 100;
        let c = new_ctx(48_000);
        assert_eq!(unsafe { cla_set_settings(c, 0, 0, 0.0, 1, 1) }, 1);
        assert_eq!(unsafe { cla_prepare_rate(c, rate as u32) }, 1);
        let t: Vec<f32> = (0..rate * 3).map(|i| 0.1 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / rate as f32).sin()).collect();
        let mut y = t.clone();
        for ch in y.chunks_mut(n) { if ch.len() == n { assert_eq!(unsafe { cla_process_48k(c, ch.as_mut_ptr(), n as u32) }, OK); } }
        let d = (rms_db(&y[rate * 2..]) - rms_db(&t[rate * 2..])).abs();
        println!("{rate} Hz tone round trip: level error {d:.3} dB");
        assert!(d < 0.3, "{rate}: {d} dB");
        unsafe { cla_free(c) };
    }
}
