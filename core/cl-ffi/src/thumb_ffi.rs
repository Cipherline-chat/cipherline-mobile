//! FFI for encrypted picture thumbnails (`cl_sync::media_thumb`). Synchronous and cheap (one SQLite read plus a ~10 KB file read), but still
//! a database read: call from a worker, never from the main / UI thread. Android uses the same calls (`ui/Attachments.kt`, `core/Avatars.kt`).
use super::ClEngine;

/// One person's picture, from one batch read.
#[derive(uniffi::Record)]
pub struct AvatarThumbFfi {
    pub user_id: String,
    /// Their current avatar attachment id (none = no picture).
    pub avatar_id: Option<String>,
    /// The decrypted thumbnail of that exact picture (image bytes the platform made earlier), when one is on disk.
    pub thumb: Option<Vec<u8>>,
}

#[uniffi::export]
impl ClEngine {
    /// The stored thumbnail of a message's picture at about `max_px` (longest side; rounded up to 128/256/384/512/768/1024), or none: draw it from
    /// `fetch_media` and hand the downsample back with `media_thumb_put`. No network, never decrypts the picture itself.
    pub fn media_thumb_get(&self, message_id: String, max_px: u32) -> Option<Vec<u8>> {
        self.engine.media_thumb_get(&message_id, max_px)
    }

    /// Keep a platform-made downsample (JPEG / PNG / WebP / HEIC, at most 768 KB) as the thumbnail. Stored as ciphertext under the picture's
    /// own file key; never fails a picture (an error only means the bytes were not a plausible thumbnail).
    pub fn media_thumb_put(&self, message_id: String, max_px: u32, bytes: Vec<u8>) -> bool {
        self.engine.media_thumb_put(&message_id, max_px, &bytes).is_ok()
    }

    /// Avatar ids and stored thumbnails for many people in one call (replaces one `avatar_id` call per avatar view).
    pub fn avatar_thumbs(&self, user_ids: Vec<String>, max_px: u32) -> Vec<AvatarThumbFfi> {
        self.engine.avatar_thumbs(&user_ids, max_px).into_iter().map(|a| AvatarThumbFfi { user_id: a.user_id, avatar_id: a.avatar_id, thumb: a.thumb }).collect()
    }

    /// Everyone known to have a picture whose thumbnail is on disk (at most `limit`), in one call: the warm-launch fill of the avatar cache.
    pub fn avatar_thumbs_known(&self, max_px: u32, limit: u32) -> Vec<AvatarThumbFfi> {
        self.engine.avatar_thumbs_known(max_px, limit).into_iter().map(|a| AvatarThumbFfi { user_id: a.user_id, avatar_id: a.avatar_id, thumb: a.thumb }).collect()
    }

    /// Keep a platform-made downsample of profile picture `avatar_id` (a no-op until that picture has been fetched once).
    pub fn avatar_thumb_put(&self, avatar_id: String, max_px: u32, bytes: Vec<u8>) -> bool {
        self.engine.avatar_thumb_put(&avatar_id, max_px, &bytes).is_ok()
    }

    /// The stored thumbnail of a server's icon (`banner = false`) or banner, or none.
    pub fn server_thumb_get(&self, server_id: String, banner: bool, max_px: u32) -> Option<Vec<u8>> {
        self.engine.server_thumb_get(&server_id, banner, max_px)
    }

    /// Keep a platform-made downsample of a STILL server icon / banner.
    pub fn server_thumb_put(&self, server_id: String, banner: bool, max_px: u32, bytes: Vec<u8>) -> bool {
        self.engine.server_thumb_put(&server_id, banner, max_px, &bytes).is_ok()
    }
}

/// Photo send prep (`cl_sync::photo_prep`): rewrites the staged outgoing file at `path` in place so it is upright with its EXIF rotation baked in and
/// carries no metadata (GPS, camera, time). FAIL CLOSED: the type is read from the file's first bytes, not from `mime`. JPEG / PNG / WebP / GIF / MP4 / MOV are
/// cleaned in place. Blocking (decode + encode of the picture): call it from a worker thread, then `queue_attachment`. Returns "stripped", "rotated",
/// "orientation_kept", "untouched" (not a picture: a document), or "needs_transcode" (HEIC / HEIF / AVIF / TIFF / RAW...: the file is UNCHANGED and still has
/// its metadata; re-encode it with the platform decoder, then call this again on the result). It is an ERROR when a picture / video cannot be cleaned or
/// something declared as an image or video type is not a format we can check: the caller must refuse the send and must NEVER send the original.
#[uniffi::export]
pub fn prepare_photo_for_send(path: String, mime: String) -> Result<String, crate::ClError> {
    use cl_sync::photo_prep::Prep;
    Ok(match cl_sync::photo_prep::prepare_photo(&path, &mime).map_err(crate::ClError::from)? {
        Prep::Untouched => "untouched",
        Prep::Stripped => "stripped",
        Prep::Rotated => "rotated",
        Prep::OrientationKept => "orientation_kept",
        Prep::NeedsTranscode => "needs_transcode",
    }.to_owned())
}

/// Same cleaning as `prepare_photo_for_send` for picture BYTES a screen is about to upload itself (server emoji, stickers): EXIF rotation baked in and
/// metadata removed for JPEG / PNG / WebP; anything else (GIF, junk) comes back unchanged. Blocking for a rotated JPEG: call from a worker.
#[uniffi::export]
pub fn clean_image_bytes(bytes: Vec<u8>) -> Vec<u8> {
    cl_sync::photo_prep::prepare_photo_bytes(&bytes).0
}
