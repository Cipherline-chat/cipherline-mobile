//! FFI for custom entrance sounds (lane call-personal): the platform-free core in `cl_sync::entrance_sound`.
//! The apps decode a file to PCM, hand a short window here to be levelled, encode the result to raw Opus
//! packets with the platform encoder, hand those back to be muxed into WebM, then store / send / receive.
use std::sync::Mutex;

use cl_sync::entrance_sound as es;

use super::{ClEngine, ClError};

fn fail(m: impl Into<String>) -> ClError {
    ClError::Failed { message: m.into() }
}

fn s16_to_f32(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect()
}

fn f32_to_s16(x: &[f32]) -> Vec<u8> {
    x.iter().flat_map(|v| ((*v * 32767.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect()
}

#[derive(uniffi::Record, Clone)]
pub struct EntranceClipFfi {
    /// Mono 48 kHz signed 16-bit little-endian PCM, ready for the Opus encoder.
    pub pcm_s16le: Vec<u8>,
    pub duration_ms: i64,
    pub input_lufs: f64,
    pub output_lufs: f64,
    pub true_peak_db: f64,
}

#[derive(uniffi::Record, Clone)]
pub struct OwnEntranceSoundFfi {
    pub id: String,
    pub size: i64,
    pub duration_ms: i64,
    pub at: i64,
}

#[derive(uniffi::Record, Clone)]
pub struct EntrancePacketResultFfi {
    /// `not-ours` | `rate` | `have` | `no-key` | `auth` | `pending` | `duplicate` | `bounds` | `invalid` | `complete`
    pub status: String,
    pub id: Option<String>,
    pub bytes: Option<Vec<u8>>,
}

/// `Some(code)` when the file must be refused before it is read (`type` | `size` | `empty`).
#[uniffi::export]
pub fn entrance_check_input_file(name: String, mime: String, size: u64) -> Option<String> {
    es::check_input_file(&name, &mime, size).map(str::to_owned)
}

/// Desktop's user-facing copy for a failure code (`type`, `size`, `too_long`, `silent`, `window too short`,
/// `too_large`, `encode_failed`, anything else = unreadable).
#[uniffi::export]
pub fn entrance_error_text(code: String) -> String {
    es::describe_error(&code)
}

#[uniffi::export]
pub fn entrance_limits() -> Vec<f64> {
    // [max clip s, min clip s, max input bytes, max source s, max encoded bytes]
    vec![es::MAX_CLIP_SECONDS, es::MIN_CLIP_SECONDS, es::MAX_INPUT_BYTES as f64, es::MAX_SOURCE_SECONDS, es::MAX_ENCODED_BYTES as f64]
}

#[uniffi::export]
pub fn entrance_bitrates() -> Vec<u32> {
    es::OPUS_BITRATES.to_vec()
}

/// Resample, trim to the window, level to -16 LUFS, limit to -1.5 dBTP, fade. `pcm_s16le` is the decoded
/// source, MONO, at `sample_rate`. Errors carry desktop's codes: `silent`, `window too short`, `bad window`.
#[uniffi::export]
pub fn entrance_process_clip(pcm_s16le: Vec<u8>, sample_rate: u32, start_s: f64, length_s: f64) -> Result<EntranceClipFfi, ClError> {
    let mono = s16_to_f32(&pcm_s16le);
    let c = es::dsp::process_clip(&mono, sample_rate, start_s, length_s).map_err(fail)?;
    Ok(EntranceClipFfi { pcm_s16le: f32_to_s16(&c.pcm), duration_ms: c.duration_ms, input_lufs: c.input_lufs, output_lufs: c.output_lufs, true_peak_db: c.true_peak_db })
}

/// Raw Opus packets (+ their timestamps in microseconds, + the encoder's OpusHead if it gave one) -> WebM.
#[uniffi::export]
pub fn entrance_mux_webm(packets: Vec<Vec<u8>>, timestamps_us: Vec<i64>, opus_head: Option<Vec<u8>>, duration_ms: f64) -> Result<Vec<u8>, ClError> {
    if packets.len() != timestamps_us.len() {
        return Err(fail("encode_failed"));
    }
    let p: Vec<es::webm::OpusPacket> = packets.into_iter().zip(timestamps_us).map(|(data, timestamp_us)| es::webm::OpusPacket { data, timestamp_us }).collect();
    es::webm::mux_opus_webm(&p, opus_head.as_deref(), duration_ms).map_err(|_| fail("encode_failed"))
}

/// Gain 0..1 for a decoded sound (interleaved s16le, `channels`, `sample_rate`); 0 = do not play.
#[uniffi::export]
pub fn entrance_listener_gain(pcm_s16le: Vec<u8>, channels: u32, sample_rate: u32) -> f64 {
    let ch = channels.max(1) as usize;
    let all = s16_to_f32(&pcm_s16le);
    let mut planes: Vec<Vec<f32>> = vec![Vec::with_capacity(all.len() / ch); ch];
    for (i, v) in all.into_iter().enumerate() {
        planes[i % ch].push(v);
    }
    es::dsp::listener_gain(&planes, sample_rate)
}

#[uniffi::export]
pub fn entrance_content_id(bytes: Vec<u8>) -> String {
    es::content_id(&bytes)
}

/// `Some(reason)` (`size` | `container` | `hash`) when these bytes are not a sound we will keep or play.
#[uniffi::export]
pub fn entrance_check_bytes(bytes: Vec<u8>, expect_id: Option<String>) -> Option<String> {
    es::check_sound_bytes(&bytes, expect_id.as_deref()).err().map(|r| r.code().to_owned())
}

/// `custom:<id>` -> `<id>`.
#[uniffi::export]
pub fn entrance_custom_id(value: String) -> Option<String> {
    es::custom_content_id(&value).map(str::to_owned)
}

/// The key sounds are sealed under, from the call's media key (base64). None = no usable key.
#[uniffi::export]
pub fn entrance_derive_key(call_key_b64: String) -> Option<Vec<u8>> {
    es::wire::derive_key(&call_key_b64)
}

#[uniffi::export]
pub fn entrance_topic() -> String {
    es::wire::TOPIC.to_owned()
}

/// Seal a sound into data-channel packets from `sender` (the local identity).
#[uniffi::export]
pub fn entrance_seal(key: Vec<u8>, id: String, bytes: Vec<u8>, sender: String) -> Result<Vec<Vec<u8>>, ClError> {
    es::wire::seal_sound(&key, &id, &bytes, &sender).map_err(fail)
}

/// Per-call receiver of other people's sounds (rate limit + bounded reassembly + verification).
#[derive(uniffi::Object)]
pub struct EntranceReceiverFfi(Mutex<es::receiver::EntranceReceiver>);

#[uniffi::export]
impl EntranceReceiverFfi {
    #[uniffi::constructor]
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self(Mutex::new(es::receiver::EntranceReceiver::new())))
    }

    pub fn on_packet(&self, sender: String, payload: Vec<u8>, key: Option<Vec<u8>>, now_ms: i64) -> EntrancePacketResultFfi {
        let out = self.0.lock().unwrap().on_packet(&sender, &payload, key.as_deref(), now_ms);
        let status = out.code().to_owned();
        match out {
            es::receiver::Outcome::Complete(id, bytes) => EntrancePacketResultFfi { status, id: Some(id), bytes: Some(bytes) },
            _ => EntrancePacketResultFfi { status, id: None, bytes: None },
        }
    }

    /// This sound is decoded and cached: stop decrypting packets for it.
    pub fn mark_have(&self, id: String) {
        self.0.lock().unwrap().mark_have(&id);
    }

    pub fn forget(&self, sender: String) {
        self.0.lock().unwrap().forget(&sender);
    }

    pub fn reset(&self) {
        self.0.lock().unwrap().reset();
    }
}

/// Per-call planner of who still needs YOUR sound.
#[derive(uniffi::Object)]
pub struct EntrancePlannerFfi(Mutex<es::planner::SendPlanner>);

#[derive(uniffi::Record, Clone)]
pub struct EntrancePlanFfi {
    /// `nothing` | `retry` | `send`
    pub action: String,
    pub retry_in_ms: i64,
    pub to: Vec<String>,
}

#[uniffi::export]
impl EntrancePlannerFfi {
    #[uniffi::constructor]
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self(Mutex::new(es::planner::SendPlanner::new())))
    }

    pub fn plan(&self, peers: Vec<String>, id: Option<String>, now_ms: i64) -> EntrancePlanFfi {
        match self.0.lock().unwrap().plan(&peers, id.as_deref(), now_ms) {
            es::planner::Plan::Nothing => EntrancePlanFfi { action: "nothing".into(), retry_in_ms: 0, to: vec![] },
            es::planner::Plan::RetryIn(ms) => EntrancePlanFfi { action: "retry".into(), retry_in_ms: ms, to: vec![] },
            es::planner::Plan::SendTo(to) => EntrancePlanFfi { action: "send".into(), retry_in_ms: 0, to },
        }
    }

    pub fn mark_sent(&self, peers: Vec<String>, id: String, now_ms: i64) {
        self.0.lock().unwrap().mark_sent(&peers, &id, now_ms);
    }

    pub fn left(&self, peer: String) {
        self.0.lock().unwrap().left(&peer);
    }
}

#[uniffi::export]
impl ClEngine {
    /// Your custom sound on this device (None when none / removed). Reaches your other devices through the
    /// own-device sync and backups (the My Emojis slot carries it).
    pub fn own_entrance_sound(&self) -> Option<OwnEntranceSoundFfi> {
        self.engine.own_sound().map(|s| OwnEntranceSoundFfi { id: s.id, size: s.size, duration_ms: s.duration_ms, at: s.at })
    }

    /// The bytes of your sound, verified against its id.
    pub fn own_entrance_sound_bytes(&self) -> Option<Vec<u8>> {
        self.engine.own_sound_bytes()
    }

    /// Keep these WebM bytes as your sound; returns its content id (turn it on with `custom:<id>`).
    pub fn own_entrance_sound_set(&self, bytes: Vec<u8>, duration_ms: i64) -> Result<String, ClError> {
        self.engine.own_sound_set(&bytes, duration_ms).map_err(|_| fail("encode_failed"))
    }

    pub fn own_entrance_sound_remove(&self) -> Result<(), ClError> {
        self.engine.own_sound_remove().map_err(|e| fail(e.to_string()))
    }
}
