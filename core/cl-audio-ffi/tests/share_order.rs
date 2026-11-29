//! ORDER PROOF for the phones' mixed share-audio fallback: the share sound is added AFTER the real capture chain (engine = noise suppression,
//! AGC / leveller, manual noise gate, mic gain), so it comes out untouched while the voice is processed. The "before" case (the old wiring, where the
//! share sound was part of the microphone buffer the engine saw) is run on the SAME signals to show what the owner was worried about.
//!
//! Frames are FloatS16 (+-32768) 10 ms blocks through the same C ABI the Android hook (JNI) and the iOS hook call.
mod common;
use cl_audio_ffi::*;
use common::*;

const N: usize = 480;

fn engine(noise: u32, gate_db: Option<f32>) -> *mut Ctx {
    let c = cla_new(48_000);
    assert!(!c.is_null());
    unsafe {
        assert_eq!(cla_set_settings(c, noise, 1, 0.0, 0, 1), 1);
        if let Some(g) = gate_db { cla_set_gate(c, 1, g); }
        cla_test_assume_speech(1);
    }
    c
}
fn to_s16(x: &[f32]) -> Vec<f32> { x.iter().map(|v| v * 32768.0).collect() }
fn to_i16(x: &[f32]) -> Vec<i16> { x.iter().map(|v| (v * 32768.0).round() as i16).collect() }
fn rms_s16_db(x: &[f32]) -> f32 { rms_db(&x.iter().map(|v| v / 32768.0).collect::<Vec<_>>()) }

/// Mic: speech for the first half then ONLY room noise; share: a steady two-tone "music" at `share_db`.
fn signals(share_db: f32) -> (Vec<f32>, Vec<f32>) {
    let mut mic = speech(4.0, -28.0, 7);
    let mut rng = Rng::new(99);
    for v in mic[96_000..].iter_mut() { *v = 0.0018 * rng.next_f32(); } // second half: room noise only (about -60 dBFS)
    let a = tone(4.0, 523.0, share_db);
    let b = tone(4.0, 1319.0, share_db - 3.0);
    let music: Vec<f32> = a.iter().zip(&b).map(|(x, y)| x + y).collect();
    (mic, music)
}

/// New order: engine on the mic alone, then the share sound added. Returns (mic after the engine, final frame, share as pushed).
fn after_engine(noise: u32, gate: Option<f32>, share_db: f32) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let (mic, music) = signals(share_db);
    let c = engine(noise, gate);
    let m = cla_share_new(0);
    let (mut proc_only, mut out, mut share_s16) = (Vec::new(), Vec::new(), Vec::new());
    for (mi, si) in mic.chunks(N).zip(music.chunks(N)) {
        if mi.len() < N { break; }
        let mut f = to_s16(mi);
        assert_eq!(unsafe { cla_process_48k_s16(c, f.as_mut_ptr(), N as u32) }, OK);
        proc_only.extend_from_slice(&f);
        let pcm = to_i16(si);
        unsafe { cla_share_push_s16(m, pcm.as_ptr(), N as u32, 48_000) };
        assert_eq!(unsafe { cla_share_mix_s16(m, f.as_mut_ptr(), N as u32, 48_000) }, 1);
        out.extend_from_slice(&f);
        share_s16.extend(pcm.iter().map(|v| *v as f32));
    }
    unsafe { cla_share_free(m); cla_free(c); cla_test_assume_speech(0); }
    (proc_only, out, share_s16)
}

/// Old order: the share sound is summed into the microphone buffer BEFORE the engine (what mixing into the mic track did).
fn before_engine(noise: u32, gate: Option<f32>, share_db: f32) -> Vec<f32> {
    let (mic, music) = signals(share_db);
    let c = engine(noise, gate);
    let mut out = Vec::new();
    for (mi, si) in mic.chunks(N).zip(music.chunks(N)) {
        if mi.len() < N { break; }
        let mut f: Vec<f32> = to_s16(mi).iter().zip(to_i16(si)).map(|(a, b)| a + b as f32).collect();
        assert_eq!(unsafe { cla_process_48k_s16(c, f.as_mut_ptr(), N as u32) }, OK);
        out.extend_from_slice(&f);
    }
    unsafe { cla_free(c); cla_test_assume_speech(0); }
    out
}

fn check_exact_and_processed(noise: u32, gate: Option<f32>, share_db: f32) {
    let (proc_only, out, share) = after_engine(noise, gate, share_db);
    // 1. the share sound is in the output EXACTLY: out - (engine output) == share, sample for sample (f32 add of two exactly represented values)
    let mut worst = 0.0f32;
    for i in 0..out.len() { worst = worst.max((out[i] - proc_only[i] - share[i]).abs()); }
    assert!(worst <= 0.01, "share must come out unprocessed: worst deviation {worst} (S16 units, 1 LSB = 1.0)");
    // 2. the voice WAS processed (the engine is not a pass-through here): the engine output differs from the raw mic by a lot
    let (mic, _) = signals(share_db);
    let raw = to_s16(&mic[..proc_only.len()]);
    let d: f32 = raw.iter().zip(&proc_only).map(|(a, b)| (a - b).abs()).sum::<f32>() / raw.len() as f32;
    assert!(d > 5.0, "the voice path must be processing (mean |diff| {d})");
}

#[test]
fn light_ns_leaves_the_share_exact_while_the_voice_is_processed() { check_exact_and_processed(1, None, -24.0); }

#[test]
fn light_ns_with_the_manual_gate_closed_on_room_noise_still_carries_the_share_exact() {
    // gate threshold -45 dBFS: the noise-only second half is gated to silence in the engine output, the share music must still be there
    let (proc_only, out, share) = after_engine(1, Some(-45.0), -30.0);
    let half = 96_000usize;
    let quiet = &proc_only[half + 24_000..]; // well after the hold time
    assert!(rms_s16_db(quiet) < -75.0, "gate should have silenced the room noise: {} dB", rms_s16_db(quiet));
    for i in half + 24_000..out.len() { assert!((out[i] - share[i]).abs() <= 0.01, "share lost at {i} while the gate was closed"); }
    assert!(rms_s16_db(&out[half + 24_000..]) > -40.0, "share music audible through the closed gate: {} dB", rms_s16_db(&out[half + 24_000..]));
}

#[test]
fn the_old_order_processed_the_share_sound_the_new_order_does_not() {
    // quiet music under a gate: in the old order the engine decides on mic + music together and rewrites it; the share sound CHANGES.
    let (_, out_new, share) = after_engine(1, Some(-45.0), -44.0);
    let out_old = before_engine(1, Some(-45.0), -44.0);
    let half = 96_000usize;
    let tail = half + 24_000..out_new.len().min(out_old.len());
    let new_db = rms_s16_db(&out_new[tail.clone()]);
    let old_db = rms_s16_db(&out_old[tail.clone()]);
    let share_db = rms_s16_db(&share[tail.clone()]);
    println!("share-only {share_db:.1} dB; new order {new_db:.1} dB; old order {old_db:.1} dB");
    assert!((new_db - share_db).abs() < 0.2, "new order keeps the share level");
    assert!(old_db < share_db - 6.0, "old order lost more than 6 dB of the share sound (gate / suppression): {old_db} vs {share_db}");
}

#[test]
fn strong_ns_leaves_the_share_exact_too() {
    // Strong runs the FastEnhancer on a worker thread; whatever it does to the voice, the sum afterwards is exact
    let (proc_only, out, share) = after_engine(2, None, -24.0);
    let mut worst = 0.0f32;
    for i in 0..out.len() { worst = worst.max((out[i] - proc_only[i] - share[i]).abs()); }
    assert!(worst <= 0.01, "worst {worst}");
}

#[test]
fn a_muted_frame_the_engine_zeroed_still_gets_the_share_sound() {
    // The manual gate zeroes the frame inside the engine; mixing is after it, so the share is not gated with it.
    let c = engine(1, Some(-20.0)); // everything the mic gives is far under -20 dBFS: gate shut after hold
    let m = cla_share_new(0);
    let music = to_i16(&tone(1.0, 700.0, -20.0));
    let mut tail_rms = 0.0;
    for (k, ch) in music.chunks(N).enumerate() {
        if ch.len() < N { break; }
        let mut f = vec![0.0f32; N];
        unsafe { cla_process_48k_s16(c, f.as_mut_ptr(), N as u32); cla_share_push_s16(m, ch.as_ptr(), N as u32, 48_000); cla_share_mix_s16(m, f.as_mut_ptr(), N as u32, 48_000); }
        if k > 60 { tail_rms = rms_s16_db(&f); }
    }
    assert!(tail_rms > -24.0 && tail_rms < -16.0, "{tail_rms}");
    unsafe { cla_share_free(m); cla_free(c); cla_test_assume_speech(0); }
}
