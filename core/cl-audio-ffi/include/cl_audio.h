/* Real-time C ABI of the shared call-audio engine (core/cl-audio via core/cl-audio-ffi).
 * Linked into libcl_ffi (Android .so / iOS .a). Swift sees it through the cl_ffiFFI module (scripts/build-ios.sh
 * adds this header to the XCFramework's module map). Keep in sync with src/lib.rs: tests/header.rs fails on drift.
 *
 * Threading: cla_process_* only from the audio thread; every other function from a control thread (they may
 * allocate and take a few ms). The audio thread never blocks: while a control call holds the lock a 10 ms frame
 * is passed through untouched (status 3).
 */
#ifndef CL_AUDIO_H
#define CL_AUDIO_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct Ctx ClaCtx;

/* Status codes of cla_process_48k*: 0 processed; otherwise the audio was left untouched. */
#define CLA_OK 0
#define CLA_BYPASS_ARGS 1   /* null / n not a non-zero multiple of 480 */
#define CLA_BYPASS_RATE 2   /* context was not created for 48000 Hz */
#define CLA_BYPASS_BUSY 3   /* a control call held the lock */
#define CLA_BYPASS_FAILED 4 /* engine failure (panic caught) */

#define CLA_STATS_WORDS 28

/* Build a context for input at sample_rate Hz (default settings: Light, auto gain). NULL on failure. Off the audio thread. */
ClaCtx *cla_new(uint32_t sample_rate);
void cla_free(ClaCtx *ctx);

/* Process n mono f32 samples at 48 kHz IN PLACE; n a non-zero multiple of 480 (10 ms). Never panics, never allocates after warm-up.
 * cla_process_48k: samples in [-1, 1].
 * cla_process_48k_s16: FloatS16 (full scale +-32768): what libwebrtc's AudioBuffer (LiveKit capture hooks, Android and iOS) holds. */
int32_t cla_process_48k(ClaCtx *ctx, float *samples, uint32_t n);
int32_t cla_process_48k_s16(ClaCtx *ctx, float *samples, uint32_t n);

/* The hook skipped the engine (reason 2 = the hook is not running at 48 kHz). Counted in cla_stats. Audio-thread safe. */
void cla_note_bypass(ClaCtx *ctx, uint32_t reason);

/* noise: 0 off, 1 light, 2/3 strong (FastEnhancer B+S on a worker thread, Light as the frame-by-frame fallback; see src/strong.rs).
 * Booleans 0/1. Returns 1 on success, 0 on failure (old settings stay). Control thread. */
uint32_t cla_set_settings(ClaCtx *ctx, uint32_t noise, uint32_t auto_gain, float manual_gain_db, uint32_t original_sound, uint32_t idle_skip);

/* A hook that runs at 16000 / 24000 / 32000 Hz (libwebrtc's APM runs at 32 kHz while software echo cancellation / NS are active, 16 kHz for a
 * 16 kHz mic) hands n = rate/100 floats per 10 ms. After this call (control thread, allocates, BEFORE the first frame of that rate) such frames
 * are resampled to 48 kHz, processed and resampled back in place by cla_process_48k*; before it they return status 1 with the audio untouched.
 * 48000 clears it. Returns 1 when `rate` is supported, else 0. */
uint32_t cla_prepare_rate(ClaCtx *ctx, uint32_t rate);

/* Manual noise gate: enabled != 0 silences the output while the raw mic level is under threshold_db (dBFS); 0 = off (default). Control thread. */
void cla_set_gate(ClaCtx *ctx, uint32_t enabled, float threshold_db);
/* 1 while audio passes, 0 while the gate holds it silent (1 when off). Lock-free. */
uint32_t cla_gate_open(ClaCtx *ctx);
/* TEST RIGS ONLY: treat every frame this thread's engines process as speech (synthetic test voices are not speech to the detector). */
void cla_test_assume_speech(uint32_t on);
/* Delay (samples at 48 kHz) a Strong call adds on top of Light. */
uint32_t cla_strong_delay_samples(void);

/* The capture device changed. has_gain != 0: start from gain_db (the remembered gain for the NEW device), else 0 dB. */
void cla_device_changed(ClaCtx *ctx, uint32_t has_gain, float gain_db);
void cla_set_initial_device_gain_db(ClaCtx *ctx, float db);
float cla_device_gain_db(ClaCtx *ctx);

/* Latest processed block's output level in dBFS (-120 = silence). Lock-free. */
float cla_level_db(ClaCtx *ctx);

/* Mic-volume percent (0..200, 100 = unity) -> manual gain dB (clamped +-40). */
float cla_gain_db_from_percent(float pct);

/* Share sound added AFTER the voice processing (the phone's mixed share-audio fallback; src/share_mix.rs). The share audio is pushed from its own
 * thread and added to the outgoing hook frame as the very last step, so it never meets noise suppression, AGC, the gate or the mic gain. */
typedef struct ShareMix ClaShareMix;
#define CLA_SHARE_STATS_WORDS 6
/* prime_ms: audio that must be waiting before mixing starts (0 when the producer runs in step with the hook, ~60 for a bursty one). Control thread. */
ClaShareMix *cla_share_new(uint32_t prime_ms);
void cla_share_free(ClaShareMix *m);
/* Producer (one thread): n mono int16 samples at rate Hz (8000..96000). Never blocks or allocates. */
void cla_share_push_s16(ClaShareMix *m, const int16_t *samples, uint32_t n, uint32_t rate);
/* Hook thread, AFTER the engine: add the share sound to n FloatS16 samples at hook_rate Hz in place. 1 = added, 0 = frame left exactly as it was. */
uint32_t cla_share_mix_s16(ClaShareMix *m, float *buf, uint32_t n, uint32_t hook_rate);
void cla_share_reset(ClaShareMix *m);
/* CLA_SHARE_STATS_WORDS words: pushed, dropped (ring full), mixed frames, underruns, stale dropped, clipped frames. */
void cla_share_stats(ClaShareMix *m, uint32_t *out);

/* CLA_STATS_WORDS u32 words; f32 values are bit patterns. Layout documented in src/lib.rs (cla_stats). */
void cla_stats(ClaCtx *ctx, uint32_t *out);

#ifdef __cplusplus
}
#endif
#endif
