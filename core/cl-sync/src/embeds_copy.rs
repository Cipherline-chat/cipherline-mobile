//! The sender's COPY of linked media (desktop `utils/linkEmbeds/mediaCopy.ts` + `prepare.ts copyPrepared` + `unfurl/ipc.ts embed:media-copy`,
//! 2026-11-24 embeds-media-everywhere). A child of [`super`] (embeds_send): it advances the same per-link state machine.
//!
//! Some media links stop working: a Discord CDN attachment link carries a signature (`?ex=…&is=…&hm=…`) that expires, after which every
//! reader gets a 404. For such a link (the unfurler decides: `cl_unfurl::media_sniff::is_expiring_media_url`) the sender's phone downloads
//! the file while the message is being written (capped, sniffed: [`cl_unfurl::media_probe::fetch_media_copy`]), encrypts it like any
//! attachment at send and puts its key in the embed (`media.file`). Readers then show / play the decrypted copy and never contact the
//! linked host.
//!
//! Size caps: an image or GIF up to 8 MB, a video up to 25 MB (`link_embeds::media_copy_cap`), and never more than the account's own upload
//! limit minus a 64 KB margin. A larger file is not copied: the embed keeps the link. The copy is an ordinary attachment: it counts against
//! the per-file cap and the upload quota, is kept for the attachment retention period, and is in backups like any attachment.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::sync::watch;

use super::{cache, net, sanitize_link_embed, Prepared, Ready, Slot, Snap};
use crate::engine::Engine;

/// Downloading the copy may take this long after the send, and uploading it (up to 25 MB) this much on top (desktop
/// `LATE_EMBED_COPY_WAIT_MS` / `LATE_EMBED_COPY_UPLOAD_MS`). Until it lands, readers see the embed with the link.
pub const LATE_COPY_WAIT: Duration = Duration::from_secs(30);
pub const LATE_COPY_UPLOAD: Duration = Duration::from_secs(60);
/// Room left for encryption overhead under the account's per-file limit.
const UPLOAD_MARGIN: u64 = 64 * 1024;
/// At most this many copies download at once (desktop `COPY_CONCURRENCY`).
const COPY_CONCURRENCY: usize = 2;
/// A copy marked pending this long at most (desktop `PENDING_TTL_MS`).
const PENDING_TTL: Duration = Duration::from_secs(120);

/// One downloaded copy: its bytes, what they are, and its upload (once: a late edit awaits the SAME upload, desktop `uploadOnce`).
pub struct MediaCopy {
    pub bytes: Vec<u8>,
    pub mime: String,
    upload: tokio::sync::Mutex<Option<watch::Receiver<Option<Option<Value>>>>>,
}

impl std::fmt::Debug for MediaCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { write!(f, "MediaCopy({} {} B)", self.mime, self.bytes.len()) }
}

impl MediaCopy {
    pub fn new(bytes: Vec<u8>, mime: String) -> Self { Self { bytes, mime, upload: tokio::sync::Mutex::new(None) } }
}

fn pending_map() -> &'static Mutex<HashMap<String, Instant>> { static P: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new(); P.get_or_init(Default::default) }
fn gate() -> &'static tokio::sync::Semaphore { static S: OnceLock<tokio::sync::Semaphore> = OnceLock::new(); S.get_or_init(|| tokio::sync::Semaphore::new(COPY_CONCURRENCY)) }

/// Is a copy of this link's media being made (the late attach waits longer for it)?
pub fn pending(url: &str) -> bool { pending_map().lock().unwrap().get(url).is_some_and(|t| *t > Instant::now()) }
fn mark(url: &str, on: bool) {
    let mut p = pending_map().lock().unwrap();
    if on { p.insert(url.to_owned(), Instant::now() + PENDING_TTL); } else { p.remove(url); }
}

/// The account's per-file upload limit as the copy cap allows (desktop `mediaCopyMaxBytes`). Set by the engine at send / sign-in.
static UPLOAD_LIMIT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(u64::MAX);
pub fn set_upload_limit(bytes: u64) { UPLOAD_LIMIT.store(if bytes > 0 { bytes } else { u64::MAX }, std::sync::atomic::Ordering::Relaxed); }
pub fn max_bytes(mime: &str) -> u64 {
    let limit = UPLOAD_LIMIT.load(std::sync::atomic::Ordering::Relaxed);
    (crate::link_embeds::media_copy_cap(mime) as u64).min(limit.saturating_sub(UPLOAD_MARGIN))
}

/// Download the copy for `url` (its preview is in the `Copying` state), then let the picture chain go on: the copy's own bytes make the picture
/// (an image re-encoded; a video's frame grabbed from the bytes in memory), else the remaining steps run as before. Never panics; on any failure
/// the preview goes on without a copy (readers use the link).
pub(super) async fn run(url: String) {
    let offer = match cache().lock().unwrap().slots.get(&url) { Some(Slot::Ready(Ready { snap: Snap::Copying, p, .. })) => p.copy_offer.clone(), _ => None };
    let Some(offer) = offer else { return };
    mark(&url, true);
    let max = max_bytes(&offer.mime) as usize;
    let got = if max == 0 { None } else {
        match (gate().acquire().await, net()) {
            (Ok(_permit), Some(n)) => cl_unfurl::media_probe::fetch_media_copy(&*n, &offer.media_url, max, &offer.mime, cl_unfurl::media_probe::COPY_TIMEOUT).await.ok(),
            _ => None,
        }
    };
    // The picture from an image copy (off the async threads).
    let pic = match &got {
        Some((bytes, facts)) if facts.mime.starts_with("image/") => { let b = bytes.clone(); tokio::task::spawn_blocking(move || cl_unfurl::thumb::reencode(&b, cl_unfurl::thumb::THUMB_MAX_EDGE)).await.ok().flatten() }
        _ => None,
    };
    finish(&url, got, pic);
    mark(&url, false);
}

pub(crate) fn finish(url: &str, got: Option<(Vec<u8>, cl_unfurl::media_sniff::MediaFacts)>, pic: Option<cl_unfurl::thumb::Encoded>) {
    let mut c = cache().lock().unwrap();
    let Some(Slot::Ready(r)) = c.slots.get_mut(url) else { return };
    if r.snap != Snap::Copying { return; }
    let old = r.p.clone();
    let real_thumb = old.thumb.clone().filter(|t| !t.designed && !t.flat);
    let mut p = Prepared { url: old.url.clone(), embed: old.embed.clone(), thumb: old.thumb.clone(), icon: old.icon.clone(), images: old.images.clone(), snapshot_pending: false, frame: old.frame.clone(), snapshot_ok: old.snapshot_ok, copy_offer: None, copy: None, transient: old.transient };
    let mut video_copy = false;
    if let Some((bytes, f)) = got {
        // The embed's media takes the file's real size / animation / duration.
        let mut e = p.embed.clone();
        if let Some(m) = e.get_mut("media").and_then(Value::as_object_mut) {
            if let (Some(w), Some(h)) = (f.width, f.height) { m.insert("width".into(), w.into()); m.insert("height".into(), h.into()); }
            if let Some(d) = f.duration_s { m.insert("duration_s".into(), serde_json::json!(d)); }
            if f.animated == Some(true) && f.mime.starts_with("image/") { m.insert("animated".into(), true.into()); }
        }
        if let Some(clean) = sanitize_link_embed(&e).filter(|x| x.get("url").and_then(Value::as_str) == Some(url)) { p.embed = clean; }
        video_copy = f.mime.starts_with("video/");
        p.copy = Some(Arc::new(MediaCopy::new(bytes, f.mime.to_owned())));
        if real_thumb.is_none() { if let Some(t) = pic { p.thumb = Some(t); } }
    }
    let has_real = p.thumb.as_ref().is_some_and(|t| !t.designed && !t.flat);
    // Still no real picture: a frame (from the copy in memory when it is a video, else from the link) and then a snapshot, as before.
    if !has_real && video_copy && p.frame.is_none() {
        p.frame = Some(super::FrameTarget { url: url.to_owned(), hosts: crate::link_embed_media::MediaHosts::Any });
    }
    let more = !has_real && (p.frame.is_some() || p.snapshot_ok);
    p.snapshot_pending = more;
    r.p = Arc::new(p);
    if more { r.snap = Snap::Pending; } else { r.snap = Snap::Done; let _ = r.done.send(true); }
}

/// The copy's attachment reference for `media.file`, uploaded ONCE (an upload that outlives `budget` keeps going and a later call awaits the
/// same one). None = no copy, over the account's limit, failed, or not up within `budget`.
pub(super) async fn file_ref(engine: &Engine, conversation_id: &str, p: &Prepared, budget: Duration) -> Option<Value> {
    let copy = p.copy.clone()?;
    p.embed.get("media")?;
    if copy.bytes.len() as u64 > max_bytes(&copy.mime) { return None; }
    let mut rx = {
        let mut slot = copy.upload.lock().await;
        let usable = slot.as_ref().is_some_and(|rx| !matches!(&*rx.borrow(), Some(None)));
        if !usable {
            // (first call, or the last upload failed: start one)
            let (tx, rx) = watch::channel::<Option<Option<Value>>>(None);
            *slot = Some(rx);
            let me = engine.arc();
            let (c2, conv) = (copy.clone(), conversation_id.to_owned());
            tokio::spawn(async move { let r = me.upload_copy(&conv, &c2.bytes).await; let _ = tx.send(Some(r)); });
        }
        slot.as_ref()?.clone()
    };
    tokio::time::timeout(budget, async {
        loop {
            if let Some(done) = rx.borrow().clone() { return done; }
            if rx.changed().await.is_err() { return None; }
        }
    }).await.ok().flatten()
}

impl Engine {
    /// The copy encrypted and uploaded like any attachment (AES-256-GCM, fresh key; octet-stream, no name): its `media.file` reference.
    async fn upload_copy(&self, conversation_id: &str, plain: &[u8]) -> Option<Value> {
        use cl_crypto::encoding::b64;
        let key = cl_crypto::blob::generate_file_key();
        let iv = cl_crypto::blob::generate_iv();
        let p = plain.to_vec();
        let n = p.len();
        let (ct, key, iv) = tokio::task::spawn_blocking(move || cl_crypto::blob::seal(&key[..], &iv, &p).map(|c| (c, key, iv))).await.ok()?.ok()?;
        let init = self.api.initiate_attachment(ct.len() as u64, "application/octet-stream", conversation_id, self.server_of_channel(conversation_id).is_some()).await.ok()?;
        self.api.put_blob(&init.upload_url, "application/octet-stream", ct, |_| {}).await.ok()?;
        Some(serde_json::json!({ "attachment_id": init.attachment_id, "file_key_b64": b64(&key[..]), "file_nonce_b64": b64(&iv), "byte_size": n }))
    }
}
