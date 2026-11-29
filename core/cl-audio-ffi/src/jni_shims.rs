//! Android JNI entry points for `chat.cipherline.nativeapp.calls.AudioEngineJni` (Kotlin `object` with
//! `@JvmStatic external` methods). They are thin: every real function is the C ABI in `lib.rs`.
//!
//! The hot call `nProcess` takes the *direct* `ByteBuffer` LiveKit's `AudioProcessorInterface.processAudio`
//! provides, resolves its address with `GetDirectBufferAddress` (JNI function-table slot 230) and works on it
//! in place: no copy, no allocation, no Java array pinning.
use crate::*;
use std::ffi::c_void;

/// `JNIEnv*` is a pointer to a pointer to the function table (an array of pointers).
type Env = *mut *const *const c_void;
const SLOT_GET_DIRECT_BUFFER_ADDRESS: usize = 230;
const SLOT_GET_DIRECT_BUFFER_CAPACITY: usize = 231;

unsafe fn direct_buffer(env: Env, buf: *mut c_void) -> (*mut f32, usize) {
    if env.is_null() || buf.is_null() { return (std::ptr::null_mut(), 0); }
    let table = *env;
    let addr: unsafe extern "system" fn(Env, *mut c_void) -> *mut c_void = std::mem::transmute(*table.add(SLOT_GET_DIRECT_BUFFER_ADDRESS));
    let cap: unsafe extern "system" fn(Env, *mut c_void) -> i64 = std::mem::transmute(*table.add(SLOT_GET_DIRECT_BUFFER_CAPACITY));
    let p = addr(env, buf);
    let c = cap(env, buf);
    if p.is_null() || c < 0 { (std::ptr::null_mut(), 0) } else { (p as *mut f32, c as usize / 4) }
}

fn ctx(h: i64) -> *mut Ctx { h as usize as *mut Ctx }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nCreate(_env: Env, _cls: *mut c_void, sample_rate: i32) -> i64 {
    if sample_rate <= 0 { return 0; }
    cla_new(sample_rate as u32) as usize as i64
}

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nFree(_env: Env, _cls: *mut c_void, h: i64) { cla_free(ctx(h)) }

/// `scaleS16 != 0`: the buffer holds FloatS16 samples (libwebrtc AudioBuffer: +-32768 full scale), else [-1, 1].
/// `numFloats` is the number of floats to process (<= the buffer's capacity). Returns the status code (0 = processed).
#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nProcess(env: Env, _cls: *mut c_void, h: i64, buffer: *mut c_void, num_floats: i32, scale_s16: i32) -> i32 {
    let (p, cap) = direct_buffer(env, buffer);
    if p.is_null() || num_floats <= 0 || num_floats as usize > cap { cla_note_bypass(ctx(h), 0); return BYPASS_ARGS; }
    if scale_s16 != 0 { cla_process_48k_s16(ctx(h), p, num_floats as u32) } else { cla_process_48k(ctx(h), p, num_floats as u32) }
}

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nNoteBypass(_env: Env, _cls: *mut c_void, h: i64, reason: i32) { cla_note_bypass(ctx(h), reason as u32) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSetSettings(_env: Env, _cls: *mut c_void, h: i64, noise: i32, auto_gain: i32, manual_gain_db: f32, original_sound: i32) -> i32 {
    cla_set_settings(ctx(h), noise as u32, auto_gain as u32, manual_gain_db, original_sound as u32, 1) as i32
}

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nPrepareRate(_env: Env, _cls: *mut c_void, h: i64, rate: i32) -> i32 { if rate <= 0 { 0 } else { cla_prepare_rate(ctx(h), rate as u32) as i32 } }

/// Debug self-test only (see `cla_test_assume_speech`).
#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nTestAssumeSpeech(_env: Env, _cls: *mut c_void, on: i32) { cla_test_assume_speech(on as u32) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSetGate(_env: Env, _cls: *mut c_void, h: i64, enabled: i32, threshold_db: f32) { cla_set_gate(ctx(h), enabled as u32, threshold_db) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nGateOpen(_env: Env, _cls: *mut c_void, h: i64) -> i32 { cla_gate_open(ctx(h)) as i32 }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nStrongDelaySamples(_env: Env, _cls: *mut c_void) -> i32 { cla_strong_delay_samples() as i32 }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nDeviceChanged(_env: Env, _cls: *mut c_void, h: i64, has_gain: i32, gain_db: f32) { cla_device_changed(ctx(h), has_gain as u32, gain_db) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSetInitialGain(_env: Env, _cls: *mut c_void, h: i64, db: f32) { cla_set_initial_device_gain_db(ctx(h), db) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nDeviceGain(_env: Env, _cls: *mut c_void, h: i64) -> f32 { cla_device_gain_db(ctx(h)) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nLevelDb(_env: Env, _cls: *mut c_void, h: i64) -> f32 { cla_level_db(ctx(h)) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nGainDbFromPercent(_env: Env, _cls: *mut c_void, pct: f32) -> f32 { gain_db_from_percent(pct) }

/// Writes the `STATS_WORDS` stats words into the direct `IntBuffer`/`ByteBuffer` (native byte order) `out`.
#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nStats(env: Env, _cls: *mut c_void, h: i64, out: *mut c_void) -> i32 {
    let (p, cap) = direct_buffer(env, out); // capacity in 4-byte units
    if p.is_null() || cap < STATS_WORDS { return 0; }
    cla_stats(ctx(h), p as *mut u32);
    STATS_WORDS as i32
}

// ── share-sound mixer (share_mix.rs); Kotlin object `ShareMixJni` is in AudioEngineJni.kt ──

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareNew(_env: Env, _cls: *mut c_void, prime_ms: i32) -> i64 { cla_share_new(prime_ms.max(0) as u32) as usize as i64 }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareFree(_env: Env, _cls: *mut c_void, h: i64) { cla_share_free(h as usize as *mut ShareMix) }

/// `buffer`: a direct ByteBuffer of little-endian int16 mono PCM, `bytes` valid bytes, at `rate` Hz.
#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSharePush(env: Env, _cls: *mut c_void, h: i64, buffer: *mut c_void, bytes: i32, rate: i32) {
    let (p, cap_floats) = direct_buffer(env, buffer);
    if p.is_null() || bytes <= 0 || rate <= 0 || (bytes as usize) > cap_floats * 4 { return; }
    cla_share_push_s16(h as usize as *mut ShareMix, p as *const i16, (bytes / 2) as u32, rate as u32)
}

/// `buffer`: the direct FloatS16 frame the capture hook gives (`numFloats` floats at `hookRate` Hz). Returns 1 when share sound was added.
#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareMix(env: Env, _cls: *mut c_void, h: i64, buffer: *mut c_void, num_floats: i32, hook_rate: i32) -> i32 {
    let (p, cap) = direct_buffer(env, buffer);
    if p.is_null() || num_floats <= 0 || num_floats as usize > cap || hook_rate <= 0 { return 0; }
    cla_share_mix_s16(h as usize as *mut ShareMix, p, num_floats as u32, hook_rate as u32) as i32
}

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareReset(_env: Env, _cls: *mut c_void, h: i64) { cla_share_reset(h as usize as *mut ShareMix) }

#[no_mangle]
pub unsafe extern "system" fn Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareStats(env: Env, _cls: *mut c_void, h: i64, out: *mut c_void) -> i32 {
    let (p, cap) = direct_buffer(env, out);
    if p.is_null() || cap < SHARE_STATS_WORDS { return 0; }
    cla_share_stats(h as usize as *mut ShareMix, p as *mut u32);
    SHARE_STATS_WORDS as i32
}
