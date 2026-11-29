//! Custom entrance sound (desktop `utils/customEntranceSound/*`): the platform-free half, shared by
//! Android and iOS through the FFI. The platforms only decode a file to PCM, encode PCM to raw Opus
//! packets (MediaCodec / AudioToolbox), play, and move the data-channel bytes; everything that decides
//! WHAT is sent and accepted lives here, byte-for-byte the desktop's:
//!
//! * [`dsp`]  — resample, trim, BS.1770 loudness normalise (-16 LUFS), true-peak limit (-1.5 dBTP), fades,
//!   and the listener-side gain cap.
//! * [`webm`] — the minimal WebM (Matroska) muxer for ONE mono Opus track (so a phone-made file plays in
//!   any Chromium `<audio>`).
//! * [`wire`] — the in-call packet format and its AES-256-GCM sealing (key = HKDF of the call key).
//! * [`receiver`] — rate limit + bounded reassembly of other people's sounds.
//! * [`own`]  — YOUR sound on this device (stored in the encrypted database, synced through the My Emojis
//!   own-device slot and backups, exactly like desktop's `entranceSound` field).
pub mod dsp;
pub mod own;
pub mod planner;
pub mod receiver;
pub mod webm;
pub mod wire;

use sha2::{Digest, Sha256};

pub const CUSTOM_PREFIX: &str = "custom:";
/// Hard cap on the encoded sound (checked after encoding, on store, on send and on receive).
pub const MAX_ENCODED_BYTES: usize = 64 * 1024;
pub const SAMPLE_RATE: u32 = 48_000;
pub const MAX_CLIP_SECONDS: f64 = 2.5;
pub const MIN_CLIP_SECONDS: f64 = 0.25;
pub const MAX_INPUT_BYTES: u64 = 20 * 1024 * 1024;
pub const MAX_SOURCE_SECONDS: f64 = 6.0 * 60.0;
pub const OPUS_BITRATES: [u32; 3] = [64_000, 48_000, 32_000];
pub const EBML_MAGIC: [u8; 4] = [0x1a, 0x45, 0xdf, 0xa3];

/// First 32 hex chars (128 bits) of SHA-256 over the exact encoded bytes.
pub fn content_id(bytes: &[u8]) -> String {
    Sha256::digest(bytes)[..16].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn is_content_id(v: &str) -> bool {
    v.len() == 32 && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `custom:<id>` -> `<id>`.
pub fn custom_content_id(v: &str) -> Option<&str> {
    v.strip_prefix(CUSTOM_PREFIX).filter(|id| is_content_id(id))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejection {
    Size,
    Container,
    Hash,
}

impl Rejection {
    pub fn code(&self) -> &'static str {
        match self {
            Rejection::Size => "size",
            Rejection::Container => "container",
            Rejection::Hash => "hash",
        }
    }
}

/// Are these bytes a custom sound we will keep or play? Size cap, WebM magic, and (with `expect_id`) the hash.
pub fn check_sound_bytes(bytes: &[u8], expect_id: Option<&str>) -> Result<(), Rejection> {
    if bytes.is_empty() || bytes.len() > MAX_ENCODED_BYTES {
        return Err(Rejection::Size);
    }
    if bytes.len() < 4 || bytes[..4] != EBML_MAGIC {
        return Err(Rejection::Container);
    }
    if let Some(id) = expect_id {
        if content_id(bytes) != id {
            return Err(Rejection::Hash);
        }
    }
    Ok(())
}

/// User-facing text for an input / processing failure code (desktop `describeSoundError`).
pub fn describe_error(code: &str) -> String {
    match code {
        "type" => "That file type is not supported. Use MP3, OGG, WAV, M4A or WebM.".into(),
        "size" => format!("That file is over {} MB.", MAX_INPUT_BYTES / (1024 * 1024)),
        "empty" => "That file is empty.".into(),
        "too_long" => "That file is longer than 6 minutes. Pick a shorter one.".into(),
        "silent" => "That part is silent. Pick a part with sound in it.".into(),
        "window too short" => format!("Pick at least {MIN_CLIP_SECONDS} seconds."),
        "too_large" => "The sound came out too big. Try a shorter part.".into(),
        "encode_failed" => "This device could not encode the sound. Try again, or try another file.".into(),
        "signed_out" => "You are signed out.".into(),
        _ => "That audio file could not be read.".into(),
    }
}

/// Cheap checks before reading a file at all (desktop `checkInputFile`): `Some(code)` when rejected.
pub fn check_input_file(name: &str, mime: &str, size: u64) -> Option<&'static str> {
    const EXT: [&str; 7] = ["mp3", "ogg", "oga", "opus", "wav", "m4a", "webm"];
    const MIMES: [&str; 14] = [
        "audio/mpeg", "audio/mp3", "audio/ogg", "audio/opus", "audio/wav", "audio/x-wav", "audio/wave", "audio/vnd.wave", "audio/mp4", "audio/x-m4a",
        "audio/m4a", "audio/aac", "audio/webm", "video/webm",
    ];
    if size == 0 {
        return Some("empty");
    }
    if size > MAX_INPUT_BYTES {
        return Some("size");
    }
    let lower = name.to_lowercase();
    let has_ext = lower.contains('.');
    let ext = lower.rsplit('.').next().unwrap_or("");
    let mime = mime.to_lowercase();
    let mime = mime.split(';').next().unwrap_or("").trim();
    let type_ok = mime.is_empty() || mime == "application/octet-stream" || MIMES.contains(&mime);
    // A known extension with a matching (or empty) type; a content-provider URI may carry no usable extension,
    // in which case the audio MIME type decides.
    let ext_ok = EXT.contains(&ext);
    if (ext_ok && type_ok) || (!has_ext && MIMES.contains(&mime)) {
        None
    } else {
        Some("type")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_container_checks() {
        let mut b = vec![0x1a, 0x45, 0xdf, 0xa3, 1, 2, 3];
        let id = content_id(&b);
        assert_eq!(id.len(), 32);
        assert!(is_content_id(&id));
        assert_eq!(custom_content_id(&format!("custom:{id}")), Some(id.as_str()));
        assert_eq!(custom_content_id("custom:xyz"), None);
        assert_eq!(check_sound_bytes(&b, Some(&id)), Ok(()));
        assert_eq!(check_sound_bytes(&b, Some(&"0".repeat(32))), Err(Rejection::Hash));
        assert_eq!(check_sound_bytes(&[], None), Err(Rejection::Size));
        assert_eq!(check_sound_bytes(&[1, 2, 3, 4], None), Err(Rejection::Container));
        b.resize(MAX_ENCODED_BYTES + 1, 0);
        assert_eq!(check_sound_bytes(&b, None), Err(Rejection::Size));
    }

    #[test]
    fn input_file_gate() {
        assert_eq!(check_input_file("a.mp3", "audio/mpeg", 10), None);
        assert_eq!(check_input_file("a.mp3", "", 10), None);
        assert_eq!(check_input_file("a.txt", "text/plain", 10), Some("type"));
        assert_eq!(check_input_file("a.mp3", "audio/mpeg", 0), Some("empty"));
        assert_eq!(check_input_file("a.mp3", "audio/mpeg", MAX_INPUT_BYTES + 1), Some("size"));
        assert_eq!(check_input_file("primary:Music/clip", "audio/mpeg", 10), None, "no extension: the audio MIME decides");
        assert_eq!(check_input_file("clip.exe", "audio/mpeg", 10), Some("type"));
    }
}
