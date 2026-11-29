//! Keeps the real-time audio C ABI (`cla_*`, Android `Java_..._AudioEngineJni_*`) in this library.
//!
//! The functions live in `cl-audio-ffi` (an rlib, so they can be unit-tested without UniFFI). A `#[no_mangle]`
//! symbol of a dependency is only guaranteed to reach the final cdylib / staticlib when something references it,
//! so this table takes the address of every exported function. Per-frame audio never goes through UniFFI: Kotlin
//! calls the JNI shims, Swift calls the `cla_*` functions through `ios/Cipherline/Calls/cl_audio.h`.
use cl_audio_ffi as a;

#[doc(hidden)]
#[allow(dead_code)] // the field only exists to keep the symbols referenced
pub struct Keep(pub &'static [*const ()]);
// SAFETY: plain function addresses, never dereferenced as data.
unsafe impl Sync for Keep {}

#[doc(hidden)]
#[used]
pub static KEEP_AUDIO_FFI: Keep = Keep(&[
    a::cla_new as *const (), a::cla_free as *const (), a::cla_process_48k as *const (), a::cla_process_48k_s16 as *const (),
    a::cla_note_bypass as *const (), a::cla_set_settings as *const (), a::cla_device_changed as *const (),
    a::cla_set_initial_device_gain_db as *const (), a::cla_device_gain_db as *const (), a::cla_gain_db_from_percent as *const (),
    a::cla_stats as *const (), a::cla_level_db as *const (),
    a::cla_set_gate as *const (), a::cla_prepare_rate as *const (), a::cla_test_assume_speech as *const (), a::cla_gate_open as *const (), a::cla_strong_delay_samples as *const (),
    a::cla_share_new as *const (), a::cla_share_free as *const (), a::cla_share_push_s16 as *const (), a::cla_share_mix_s16 as *const (), a::cla_share_reset as *const (), a::cla_share_stats as *const (),
]);

#[cfg(not(target_os = "ios"))]
#[doc(hidden)]
#[used]
pub static KEEP_AUDIO_JNI: Keep = Keep(&[
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nCreate as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nFree as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nProcess as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nNoteBypass as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSetSettings as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nDeviceChanged as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSetInitialGain as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nDeviceGain as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nGainDbFromPercent as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nStats as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nLevelDb as *const (),
    a::cla_stats as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSetGate as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nPrepareRate as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nTestAssumeSpeech as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nGateOpen as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nStrongDelaySamples as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareNew as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareFree as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nSharePush as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareMix as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareReset as *const (),
    a::jni_shims::Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nShareStats as *const (),
]);
