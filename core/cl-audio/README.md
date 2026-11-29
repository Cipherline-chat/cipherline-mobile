# cl-audio

Cipherline's call-audio engine in pure Rust. Microphone samples go in (any sample rate, any block size);
cleaned, level-normalised **48 kHz mono f32** comes out. Pure Rust build (no C++, no meson), so the same code
runs natively (Windows / macOS / Linux / Android / iOS) and as WebAssembly in an `AudioWorklet`.

> Status: used by the desktop renderer as an opt-in, default-off audio engine (`apps/desktop`, Settings → Voice & Video →
> Audio engine, "New (beta)"), via the wasm build below. No other app uses it yet.

```text
mic -> bad-sample guard -> [resample to 48 kHz] -> 80 Hz high-pass -> noise model -> loud-voice guard
    -> leveller (per-device level + phrase levelling) -> WebRTC AGC2 + limiter + HPF -> 48 kHz out
```

## What each stage does, and why

| Stage | What | Why |
|---|---|---|
| Bad-sample guard | non-finite -> 0, `\|x\| > 4` clamped, samples `>= 0.999` counted (`input_clip_count`) | A driver glitch must never reach the models or the network. |
| Resampler (`rubato` FFT) | any rate 8-384 kHz -> 48 kHz, 10 ms chunks | Devices run at 44.1/48/16 kHz etc.; the chain is fixed at 48 kHz / 480-sample frames. |
| 80 Hz high-pass | 2nd order, first thing in the chain | Removes DC offset and mains hum before anything measures level. |
| Noise model | **RNNoise** (`nnnoiseless`, Light) or **DeepFilterNet 3** (`dfn` feature, Strong) | Removes keyboard, fans, room noise. |
| Strong watchdog | Strong only: input voiced (periodic AND RNNoise says speech) and within 20 dB of the tracked speech level (floor -42 dBFS) while the model output is > 25 dB below it for > 300 ms (pauses <= 500 ms do not reset) -> crossfade to the input until the model recovers; the leveller then listens to the input too. `Stats::watchdog_frames` | In pre-leveller mode the detector listens to the model's output: a model that wrongly deletes a voice (the clipped-shout case) would leave the engine deaf. Broadband noise is not periodic, so a vacuum never trips it. |
| Loud-voice guard | a voiced frame >= 8 dB above the tracked normal level bypasses the model if the model is cutting it by >= 6 dB | Noise models treat a shout as noise and duck it. Must also be periodic (70-500 Hz pitch) so bangs never qualify. |
| Leveller (`trim.rs`) | the talker's level = 75th percentile of the last 0.4 s of speech frames, smoothed over 1.2 s unless it steps by > 6 dB; steers it to -22 dBFS inside -12..+16 dB (up at most 30 dB/s, down at most 150 dB/s, no make-up gain); only speech teaches it; the lift is capped so the post-model pause floor lifted stays under -60 dBFS | Brings every microphone to the same loudness, whatever the OS gain, and follows a talker who leans in or sits back within a second. The settled gain is the **device gain**: persist it (below). |
| Voice lift gate (`trim.rs`, `chain.rs`) | The leveller's lift (gain above the make-up gain, 0 dB) is applied only while the speech detector says a person is talking (`Talking`, with its 192 ms hold); between phrases the applied gain ramps back to the make-up gain (out at 200 dB/s, in at 800 dB/s). The learned gain keeps its value. `trim.lift_only_talking` | Breathing, mouth noise, room noise and crunches the noise model leaves in were turned up by the same gain as the voice. |
| Compressor + peak ceiling (`chain.rs`) | frame level above `COMP_THRESHOLD_DBFS` is divided by `COMP_RATIO`; after the fixed -1 dB trim a memoryless tanh shoulder keeps every sample under `OUT_CEILING_DB` | Calls never get above a set volume, however loud the talker. |
| WebRTC AGC2 + limiter + HPF | pure-Rust `sonora` | Final adaptive gain, hard limiter so nothing clips, WebRTC high-pass. |
| Idle skip | after 1 s of digital silence (hardware-muted mic) no DSP runs; state is kept | Saves CPU while muted; `muted_at_device` lets the UI say "you are muted at the device". |
| Auto-rebuild | a stage that emits a non-finite sample gets rebuilt (device gain kept); the frame is replaced by silence | A numerical blow-up never reaches the caller. |

## Profiles

All numbers live in one file, [`src/profiles.rs`](src/profiles.rs), and mirror the owner-approved offline-rig configs
(`l3_up4`, `d4_ll`, `d4_lim`) with `trim.max_up_db = 45` (raised from 39 after the robustness tests). A unit test
deserialises `tests/fixtures/profiles/{light,strong,strong_std}.json` (the rig JSON with that one edit and the
absolute model path removed) and asserts equality, so the two cannot drift.

| Profile | Noise model | Leveller | Notes |
|---|---|---|---|
| `Light` (default) | RNNoise | **after** the model | No gate. ~42x real time natively, ~28x as wasm on a busy dev box. |
| `Strong` | DeepFilterNet 3 **low-delay** (36 MB, you supply the bytes) | **before** the model (the model always sees a normalised level; the detector reads its output) | 480 samples delay. Falls back to `StrongStd` if no bytes were given. |
| `StrongStd` | DeepFilterNet 3 standard model bundled in `deep_filter`, attenuation limit 30 dB | before | 1440 samples delay. |
| `Off` | none | stand-alone (own VAD) | Leveller + AGC only. |

Without the `dfn` feature `Strong` / `StrongStd` run the FastEnhancer B+S stage (`src/ns_fastenh.rs`: two 16 kHz models averaged, fed through a gentle scipy-style 16 kHz resampler that keeps 7-8 kHz; mic high band above 7.5 kHz kept and scaled; 3072 samples of delay; no voice cap); `Stats::effective_noise` always tells you what actually runs.

## API

```rust
use cl_audio::{Engine, NoiseProfile, Settings};

let mut engine = Engine::new(&Settings::default(), 44_100)?;   // Light, auto gain, idle skip
engine.set_initial_device_gain_db(saved_gain_for_this_mic);     // optional, see below

let mut out = Vec::with_capacity(4800);
loop {
    out.clear();
    engine.push_into(&mic_block, &mut out);                     // any block size; appends 48 kHz mono
    // send `out` ...
}
save_gain_for_this_mic(engine.device_gain_db());
```

* `Settings { noise, auto_gain, manual_gain_db, original_sound, idle_skip }`. With `auto_gain: false` a fixed
  `manual_gain_db` (+-40 dB) replaces the leveller and the limiter/HPF still run. `original_sound: true` bypasses
  everything except the bad-sample guard (and resampling when the rate is not 48 kHz): bit-exact at 48 kHz.
* `Engine::new(&Settings, rate)`: warms the models up (do it off the audio thread; allocates).
* `push(&[f32]) -> Vec<f32>` and `push_into(&[f32], &mut Vec<f32>)` (appends). Output is produced in 10 ms frames,
  so `push` returns 0, 480, 960 ... samples; total output lags input by `delay_samples()`.
  `push_into` does **not allocate** in steady state (asserted by `tests/no_alloc.rs`, 0 allocations for Light/Off).
  Inputs larger than 4800 samples are processed in 4800-sample slices, so internal queues stay bounded.
* `set_sample_rate(rate)`: new input rate mid-stream; ALL processing state is kept (a rate change alone is not always a new mic).
* `device_changed(Option<f32>)`: **call this when the capture device changes.** Clears the leveller trackers, the loud-voice
  reference, the AGC2 state, RNNoise's state and the input filter, and starts from the given remembered gain (or 0 dB).
  A Strong profile rebuilds DeepFilterNet (about 1 s; call off the audio thread). Without the call the leveller still
  self-heals (2 s of confident speech 22 dB below the learned level, or 4 s of speech 15 dB above the fast/slow gap, re-seeds
  the trackers) but that is slower and, for hot -> quiet, incomplete (see Known issues).
* `set_settings(&Settings)`: rebuilds the chain (noise-model state restarts) but **keeps the learned device gain**.
  Toggling only `original_sound` / `idle_skip` touches nothing.
* `set_strong_model(Vec<u8>)`: the DFN3 low-delay `tar.gz` (not bundled: 36 MB). Invalid bytes return `Err`, the old chain stays.
  Source: `models/DeepFilterNet3_ll_onnx.tar.gz` in the DeepFilterNet repo (rev `7b14b895`).
* `delay_samples()`, `queued_samples()`, `stats()` / `take_stats()` (`frames, bad_samples, clamped, resets,
  idle_frames, input_clip_count, input_level_dbfs, device_gain_db, last_speech_prob, muted_at_device,
  effective_noise`). Diagnostics only: no audio or content is ever logged or stored.
* Errors (`Error`) only occur at construction / reconfiguration. `push*` never fails and never panics
  (`#![deny(clippy::unwrap_used, clippy::expect_used)]` in the library).

### Persisting the device gain

The leveller learns, per microphone, how much gain brings that device to target. A cold start takes ~2 s
(18 dB/s) before the first words are at level. Persist it per input device and restore it next call:

```rust
let g = engine.device_gain_db();             // e.g. at call end, or every ~30 s; key it by the device id
// next call, right after Engine::new and before the first push:
engine.set_initial_device_gain_db(g);        // clamped to the leveller range, NaN ignored
```

Restoring a gain also starts AGC2 "warm" (initial gain 1 dB instead of the profile's 10 dB, which would make the
first second 6-9 dB too loud). That is the only deliberate departure from the rig numbers, and it applies only
to the restored-gain path. Store it with the other per-device audio settings in `secureLocalStore`; it is a
number, not content.

## Tests

```bash
cd crates
export CARGO_TARGET_DIR=/some/scratch/dir          # keep the target dir out of the repo / on a roomy disk
cargo test -p cl-audio                              # Light + Off: unit + behavioural + no-alloc
cargo test -p cl-audio --features dfn               # adds StrongStd and Strong (see below)
CL_AUDIO_STRONG_MODEL=/path/DeepFilterNet3_ll_onnx.tar.gz cargo test -p cl-audio --features dfn   # Strong with the real low-delay model
cargo test -p cl-audio --release -- --ignored soak # 10-minute soaks
cargo clippy -p cl-audio --all-targets [--features dfn]
```

All test audio is **synthesised in code** (`tests/common/mod.rs`: gliding-pitch pulse train through three gliding
formant resonators, syllable envelope, breath and room noise); `tests/vad_synth.rs` proves the RNNoise VAD fires on it.
Never add recordings of real voices to this repo.
`tests/engine.rs` covers: bit-exact original sound, block-size invariance (64..4096 and random), sample rates
8-192 kHz, level normalisation -55..-10 dBFS, NaN/Inf/+-100 bursts, 6 s digital-silence mute, DC offset and hum,
mid-stream rate/settings changes, persisted device gain, manual gain, huge pushes, and the 10-minute soak
(`#[ignore]`).

Known issues (all found by these tests; none fixed because they are properties of the approved rig pipeline):

* **Strong with the real low-delay model**: an UNANNOUNCED hot -> quiet mic swap does not recover in 18 s (output < -60
  dBFS). `device_changed` recovers. The test skips that case only when `CL_AUDIO_STRONG_MODEL` is set. (The other case
  that used to be here, a clipped 3 s shout leaving the model muting speech for ~6 s, is handled by the Strong watchdog,
  below.) Needs a look on real recordings before Strong ships as a default.
* Unannounced quiet -> hot swap (38 dB step) converges in ~10 s; hot -> quiet (Light) settles 5-7 dB under a fresh engine.
* A 3 s shout lowers the following speech by ~3.5 dB for ~7 s (the slow tracker absorbs part of it); no re-seed happens.
* `Off` (no noise model): the leveller VAD is fooled by 60 Hz hum and by garbage bursts; no claim is made for them.
* 8 kHz input (above).

Known limitation (documented in the test): 8 kHz (telephone-band) input comes out ~12 dB hotter than the same
speech at 16 kHz+ (RNNoise removes ~9 dB of such a narrow signal and AGC2 over-compensates; the limiter holds it).
16 kHz and above are within 5 dB of the 48 kHz result.

### Offline parity tool

`cargo run --release -p cl-audio --example process_wav [--features dfn] -- <off|light|strong|strong_std> in.wav out.wav [--model f] [--block n]`
streams a WAV through `Engine` exactly as a client would and writes 48 kHz f32. Do not commit WAVs.

## Native addon (Strong in the desktop app)

`crates/cl-audio-node` wraps `Engine` for Node: `process480(Float32Array)` in place, `setSettings`, `setStrongModel`, `deviceChanged`, stats.
It never throws for bad values and catches engine panics (build profile `addon` = release + `panic = "unwind"`): the frame passes through
and `failed()` turns true. Desktop runs it in an Electron utility process and the page's AudioWorklet talks to it over a MessagePort
(`apps/desktop/electron/audio-engine-*.ts`, `src/audio/clAudioWorklet.js` native mode, docs/plans/audio-strong-native-ci.md).
`scripts/build-audio-node.sh` builds and copies it to `apps/desktop/build/Release/cl_audio_node.node`.

## WebAssembly

`crates/cl-audio-wasm` is a `cdylib` with a plain C ABI (no wasm-bindgen): Light/Off for the worklet, Strong (FastEnhancer B+S) for the worker, one binary. See
[`../cl-audio-wasm/README.md`](../cl-audio-wasm/README.md). Build with `scripts/build-audio-wasm.sh`
(SIMD128, opt-level 3). `node crates/cl-audio-wasm/test/smoke.mjs` pushes 20 s of synthetic speech in 128-sample quanta.

### Rebuilding the wasm the desktop app ships (commit it with the crate change)

The desktop renderer ships a checked-in build of this crate (opt-in "New (beta)" audio engine). After ANY change under
`crates/` that affects the binary (Rust, `Cargo.toml`, `Cargo.lock`; Markdown does not count), commit the crate change
first, then rebuild and re-install:

```bash
export CARGO_TARGET_DIR=/some/scratch/dir                     # keep the target dir off the repo
scripts/build-audio-wasm.sh                                   # -> $CARGO_TARGET_DIR/wasm32-unknown-unknown/release/cl_audio_wasm.wasm
node apps/desktop/scripts/gen-cl-audio-wasm.mjs               # installs it + records the crates/ commit and sha256
git add apps/desktop/src/audio/engine && git commit
```

`gen-cl-audio-wasm.mjs` writes `apps/desktop/src/audio/engine/{cl_audio.wasm, cl_audio.wasm.json, clAudioWasmBase64.ts}`
(the base64 module is what the renderer actually loads, like the Speex wasm: no fetch, no CSP change) and refuses to run
while `crates/` has uncommitted changes. `npx vitest run src/audio/engine/clAudioWasm.test.ts` (in `apps/desktop`) fails when
the sha256 on disk disagrees with the json, when the base64 module disagrees with the wasm, or when a commit touched
`crates/` after the recorded one, i.e. when the shipped binary is stale. Rust builds are not bit-reproducible across
toolchains, so a rebuild on another machine produces a different sha256 even from the same commit; that is expected.

## Third-party licences (from crate metadata, verified)

| Dependency | Licence | Notes |
|---|---|---|
| `nnnoiseless` 0.5.2 | BSD-3-Clause | Rust port of Xiph RNNoise; embeds the RNNoise model weights (Xiph/Mozilla copyright notices in its `COPYING`). |
| `sonora` 0.3.0 (+ `sonora-*`) | BSD-3-Clause | Pure-Rust port of the WebRTC audio-processing module. |
| `rubato` 0.14.1 | MIT | |
| `deep_filter` (git `Rikorose/DeepFilterNet` @ `7b14b895`), feature `dfn` | MIT OR Apache-2.0 | The DeepFilterNet README states "all code and model weights in this repository are dual-licensed" MIT / Apache-2.0, which covers the bundled standard model and the low-delay `DeepFilterNet3_ll_onnx.tar.gz`. |
| `ndarray` 0.15 | MIT OR Apache-2.0 | `dfn` only. |
| dev only: `hound`, `serde`, `serde_json` | Apache-2.0 / MIT | |

The `dfn` dependency tree (103 + packages, tract 0.21.4 etc.) was checked from `cargo metadata`: no GPL/LGPL/AGPL/SSPL.
Single-licence entries outside the repo's allow list: `zlib-rs` (Zlib), `tiny-keccak` (CC0-1.0); both permissive.
The BSD-3-Clause / MIT / Apache notices for the wasm build are in `apps/desktop/LICENSES.md` ("Rust call-audio engine").

## Layout

```
crates/Cargo.toml          workspace (cl-audio, cl-audio-wasm, cl-audio-node); Cargo.lock is committed
crates/cl-audio/src/       lib, engine (public API), chain, ns (RNNoise/DFN3/VAD/guard), trim (leveller), apm (sonora), profiles, config
crates/cl-audio/tests/     engine.rs, vad_synth.rs, no_alloc.rs, common/ (synth), fixtures/profiles/*.json
crates/cl-audio/examples/  process_wav.rs
crates/cl-audio-wasm/      C-ABI cdylib + README + test/smoke.mjs
crates/cl-audio-node/      Node-API addon (cl-audio + `dfn`, Strong) for the desktop audio utility process: src/core.rs (pure, tested), src/node.rs (napi binding); build with scripts/build-audio-node.sh
scripts/build-audio-wasm.sh
```
