//! End-to-end tests of own-device sync: two (or three) real engines — real identities, real
//! prekeys, real v3 envelopes, real encrypted databases and sealed files — talking through an
//! in-memory stand-in for the `/v1/history` + `/v1/keys` routes. The stand-in stores exactly the
//! bytes a client uploads, so the tests can also assert what the SERVER would be able to read.
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use cl_crypto::envelope::RecipientDevice;
use cl_crypto::identity;
use cl_net::{ApiConfig, TokenPair};
use cl_store::repo::{self, Message};
use serde_json::{json, Value};

use super::slot::OwnIdentity;
use crate::klipy;
use super::*;
use super::rail as own_rail;
use crate::engine::{keys as k, EngineConfig};

// ── the fake server ────────────────────────────────────────────────────────────────────────

struct DeviceRec {
    user_id: String,
    device_id: String,
    identity_pub: String,
    spk_pub: String,
    spk_sig: String,
    otps: Vec<(u32, String)>,
}

#[derive(Default)]
struct Server {
    slots: Mutex<HashMap<(String, String), (Vec<u8>, u64)>>,
    devices: Mutex<Vec<DeviceRec>>,
    counter: Mutex<u64>,
    uploads: Mutex<u32>,
    prekey_bundle_calls: Mutex<u32>,
}

/// Fault and timing controls for one client's connection (tests of interleavings and outages).
#[derive(Default)]
pub(crate) struct Ctl {
    /// The next N uploads fail (a 5xx / dropped connection).
    fail_uploads: AtomicU32,
    /// The next N prekey-bundle lookups fail.
    fail_prekeys: AtomicU32,
    /// The next upload parks inside the server until `release` is notified; `entered` says it got there.
    block_next_upload: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
    /// Probes made (`slot_meta`) and downloads made, for "the poll costs one GET" assertions.
    metas: AtomicU32,
    downloads: AtomicU32,
}

/// One client's view of the server: a user id (slots are per user) and the transport trait.
pub(crate) struct Net {
    server: Arc<Server>,
    user: String,
    ctl: Ctl,
}

impl Transport for Arc<Net> {
    async fn slot_meta(&self, slot: &str) -> Result<Option<String>> { (**self).slot_meta(slot).await }
    async fn slot_download(&self, slot: &str) -> Result<Option<Vec<u8>>> { (**self).slot_download(slot).await }
    async fn slot_upload(&self, slot: &str, bytes: Vec<u8>) -> Result<()> { (**self).slot_upload(slot, bytes).await }
    async fn own_identities(&self) -> Result<Option<Vec<OwnIdentity>>> { (**self).own_identities().await }
    async fn own_devices(&self) -> Result<Vec<RecipientDevice>> { (**self).own_devices().await }
}

impl Transport for Net {
    async fn slot_meta(&self, slot: &str) -> Result<Option<String>> {
        self.ctl.metas.fetch_add(1, Ordering::Relaxed);
        Ok(self.server.slots.lock().unwrap().get(&(self.user.clone(), slot.into())).map(|(_, n)| format!("2026-01-01T00:00:{n:02}.000Z")))
    }
    async fn slot_download(&self, slot: &str) -> Result<Option<Vec<u8>>> {
        self.ctl.downloads.fetch_add(1, Ordering::Relaxed);
        Ok(self.server.slots.lock().unwrap().get(&(self.user.clone(), slot.into())).map(|(b, _)| b.clone()))
    }
    async fn slot_upload(&self, slot: &str, bytes: Vec<u8>) -> Result<()> {
        if self.ctl.block_next_upload.swap(false, Ordering::SeqCst) {
            self.ctl.entered.notify_one();
            self.ctl.release.notified().await;
        }
        if self.ctl.fail_uploads.load(Ordering::SeqCst) > 0 {
            self.ctl.fail_uploads.fetch_sub(1, Ordering::SeqCst);
            return Err(SyncError::State("upload failed (injected)".into()));
        }
        let mut c = self.server.counter.lock().unwrap();
        *c += 1;
        *self.server.uploads.lock().unwrap() += 1;
        self.server.slots.lock().unwrap().insert((self.user.clone(), slot.into()), (bytes, *c));
        Ok(())
    }
    async fn own_identities(&self) -> Result<Option<Vec<OwnIdentity>>> {
        Ok(Some(self.server.devices.lock().unwrap().iter().filter(|d| d.user_id == self.user).map(|d| OwnIdentity { device_id: d.device_id.clone(), identity_key_pub_b64: d.identity_pub.clone() }).collect()))
    }
    async fn own_devices(&self) -> Result<Vec<RecipientDevice>> {
        if self.ctl.fail_prekeys.load(Ordering::SeqCst) > 0 {
            self.ctl.fail_prekeys.fetch_sub(1, Ordering::SeqCst);
            return Err(SyncError::State("prekey bundle failed (injected)".into()));
        }
        *self.server.prekey_bundle_calls.lock().unwrap() += 1;
        let mut devs = self.server.devices.lock().unwrap();
        Ok(devs.iter_mut().filter(|d| d.user_id == self.user).map(|d| RecipientDevice {
            device_id: d.device_id.clone(), identity_pub_b64: d.identity_pub.clone(), spk_pub_b64: d.spk_pub.clone(), spk_sig_b64: d.spk_sig.clone(),
            // The server hands out each one-time prekey once.
            otp: (!d.otps.is_empty()).then(|| d.otps.remove(0)),
        }).collect())
    }
}

// ── test devices ───────────────────────────────────────────────────────────────────────────

static DIRS: AtomicU32 = AtomicU32::new(0);

struct Dev {
    e: Arc<Engine>,
    net: Arc<Net>,
    dir: PathBuf,
}

impl Drop for Dev {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A signed-in engine with a real identity. `register: false` is a device whose keys the server
/// has never been told about (a planted/unknown device).
fn device(server: &Arc<Server>, user: &str, device_id: &str, register: bool) -> Dev {
    let dir = std::env::temp_dir().join(format!("cl-own-sync-{}-{}", std::process::id(), DIRS.fetch_add(1, Ordering::Relaxed)));
    let e = Engine::open(EngineConfig {
        db_path: None,
        db_key: [7u8; 32],
        api: ApiConfig { base_url: "http://127.0.0.1:1/v1".into(), ws_url: "ws://127.0.0.1:1".into(), app_version: "0.2.0".into(), platform: "android".into(), attest_secret: None, extra_roots_pem: None, resolve_overrides: vec![] },
        device_name: "test".into(),
        media_dir: Some(dir.clone()),
    })
    .unwrap();
    let id = cl_crypto::keys::generate_ed25519();
    let bundle = identity::generate_bundle(&id);
    e.with_store(|s| {
        let c = s.conn();
        repo::meta_set(c, k::USER_ID, user).unwrap();
        repo::meta_set(c, k::DEVICE_ID, device_id).unwrap();
        repo::meta_set(c, k::IDENTITY_SEED, &cl_crypto::encoding::hex(&id.to_bytes())).unwrap();
        let spk = &bundle.signed_prekey;
        repo::put_prekey(c, "spk", &repo::StoredPrekey { id: spk.id, private: spk.private.clone(), pub_b64: spk.pub_b64.clone(), sig_b64: Some(spk.sig_b64.clone()) }, 0).unwrap();
        for o in &bundle.one_time_prekeys {
            repo::put_prekey(c, "otp", &repo::StoredPrekey { id: o.id, private: o.private.clone(), pub_b64: o.pub_b64.clone(), sig_b64: None }, 0).unwrap();
        }
    });
    e.api.set_tokens(Some(TokenPair { access: "a".into(), refresh: "r".into() }));
    if register {
        server.devices.lock().unwrap().push(DeviceRec {
            user_id: user.into(),
            device_id: device_id.into(),
            identity_pub: bundle.identity_key_pub_b64.clone(),
            spk_pub: bundle.signed_prekey.pub_b64.clone(),
            spk_sig: bundle.signed_prekey.sig_b64.clone(),
            otps: bundle.one_time_prekeys.iter().map(|o| (o.id, o.pub_b64.clone())).collect(),
        });
    }
    Dev { e, net: Arc::new(Net { server: server.clone(), user: user.into(), ctl: Ctl::default() }), dir }
}

impl Dev {
    /// Pull, then publish when due — what a foreground sync does.
    async fn sync(&self, slot: OwnSlot) {
        self.e.run_own_slot_with(slot, true, &self.net).await;
    }
    async fn sync_all(&self) {
        for s in OwnSlot::ALL {
            self.sync(s).await;
        }
    }
}

fn two() -> (Arc<Server>, Dev, Dev) {
    let server = Arc::new(Server::default());
    let a = device(&server, "me", "dev-a", true);
    let b = device(&server, "me", "dev-b", true);
    (server, a, b)
}

fn put_message(e: &Engine, conv: &str, id: &str) {
    e.with_store(|s| {
        repo::ensure_conversation(s.conn(), conv, "t").unwrap();
        repo::insert_message(s.conn(), &Message {
            id: id.into(), conversation_id: conv.into(), author_user_id: Some("them".into()), author_device_id: None, kind: "text".into(),
            content_json: "{}".into(), body_text: Some("hi".into()), sent_at: "t".into(), order_at: "t".into(), status: "received".into(),
            edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }).unwrap();
    });
}

fn slot_bytes(server: &Server, user: &str, slot: &str) -> Vec<u8> {
    server.slots.lock().unwrap().get(&(user.to_owned(), slot.to_owned())).map(|(b, _)| b.clone()).unwrap_or_default()
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// A minimal valid GIF (header + a trailer), distinct per `n`.
fn gif(n: u8) -> Vec<u8> {
    let mut v = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;".to_vec();
    v.push(n);
    v
}

fn png(n: u8) -> Vec<u8> {
    let mut v = vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
    v.extend_from_slice(b"pretend-png-body");
    v.push(n);
    v
}

fn klipy_gif(slug: &str) -> klipy::GifRef {
    klipy::GifRef { slug: slug.into(), title: Some("Happy dance".into()), media: klipy::Media { url: "https://static1.klipy.com/ii/a/md/b.webp".into(), width: 498, height: 480, mime: "image/webp".into() } }
}

fn gif_files_on_disk(d: &Dev) -> Vec<String> {
    std::fs::read_dir(d.dir.join("own").join("gifs")).map(|r| r.filter_map(|x| x.ok()).map(|x| x.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default()
}

fn all_files_under(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = vec![];
    if let Ok(rd) = std::fs::read_dir(dir) {
        for en in rd.flatten() {
            let p = en.path();
            if p.is_dir() { out.extend(all_files_under(&p)); } else { out.push(p); }
        }
    }
    out
}

/// Open a published blob with `reader`'s keys and return its plaintext payload.
async fn open_blob(reader: &Dev, blob: &[u8], magic: &str, slot: &str) -> Value {
    let (envelope, body) = slot::parse_frame(magic, blob).unwrap();
    let (key, _) = unwrap_key(&reader.e, &reader.net, slot, &envelope).await.unwrap();
    serde_json::from_str(&decrypt_body(&key, body).unwrap()).unwrap()
}

// ── personal pins and channel saves ────────────────────────────────────────────────────────

#[tokio::test]
async fn a_pin_made_on_one_device_reaches_the_other_and_an_unpin_follows_it_back() {
    let (server, a, b) = two();
    put_message(&a.e, "conv-1", "msg-secret-1");
    put_message(&b.e, "conv-1", "msg-secret-1");
    a.e.set_pinned("msg-secret-1", true).unwrap();
    a.sync(OwnSlot::Saves).await;
    b.sync(OwnSlot::Saves).await;
    assert_eq!(b.e.with_store(|s| repo::pinned_ids(s.conn(), "conv-1")).unwrap(), vec!["msg-secret-1".to_string()]);
    assert!(b.e.with_store(|s| repo::message(s.conn(), "msg-secret-1")).unwrap().unwrap().saved, "a pin that arrives means save-forever");

    // The server holds one blob and can read neither the conversation nor the message id.
    let blob = slot_bytes(&server, "me", "personal_saves");
    assert!(blob.starts_with(b"CLSAV1"));
    assert!(!contains(&blob, "msg-secret-1") && !contains(&blob, "conv-1"));

    // B unpins later; A learns it.
    let later = cl_net::api::now_ms() + 10_000;
    b.e.with_store(|s| repo::apply_pin_op(s.conn(), "conv-1", "msg-secret-1", false, later)).unwrap();
    b.e.own_sync_changed(OwnSlot::Saves);
    b.sync(OwnSlot::Saves).await;
    a.sync(OwnSlot::Saves).await;
    assert!(a.e.with_store(|s| repo::pinned_ids(s.conn(), "conv-1")).unwrap().is_empty());
    assert_eq!(a.e.with_store(|s| repo::all_pins(s.conn())).unwrap(), vec![("conv-1".into(), "msg-secret-1".into(), false, later)], "the tombstone is kept");
}

#[tokio::test]
async fn a_stale_remote_snapshot_cannot_undo_a_newer_local_unpin() {
    let (_server, a, b) = two();
    a.e.with_store(|s| repo::apply_pin_op(s.conn(), "c", "m", true, 1_000)).unwrap();
    a.e.own_sync_changed(OwnSlot::Saves);
    a.sync(OwnSlot::Saves).await;
    // B unpinned LATER, before ever pulling A's snapshot.
    b.e.with_store(|s| repo::apply_pin_op(s.conn(), "c", "m", false, 2_000)).unwrap();
    b.e.own_sync_changed(OwnSlot::Saves);
    b.sync(OwnSlot::Saves).await;
    assert!(b.e.with_store(|s| repo::pinned_ids(s.conn(), "c")).unwrap().is_empty(), "newer unpin wins over the older pin");
    // ...and B published it, so A converges to the unpin too.
    a.sync(OwnSlot::Saves).await;
    assert!(a.e.with_store(|s| repo::pinned_ids(s.conn(), "c")).unwrap().is_empty());
}

#[tokio::test]
async fn channel_save_for_me_syncs_and_keeps_the_row_out_of_the_retention_sweep() {
    let (_server, a, b) = two();
    put_message(&b.e, "chan-1", "row-1");
    a.e.set_channel_saved("chan-1", "row-1", true).unwrap();
    assert_eq!(a.e.channel_saved_ids("chan-1"), vec!["row-1".to_string()]);
    a.sync(OwnSlot::Saves).await;
    b.sync(OwnSlot::Saves).await;
    assert_eq!(b.e.channel_saved_ids("chan-1"), vec!["row-1".to_string()]);
    // B never saved it itself, yet the sweep treats it as saved.
    let rows = b.e.with_store(|s| repo::sweep_candidates(s.conn(), None, "z")).unwrap();
    assert!(rows.iter().find(|r| r.id == "row-1").unwrap().saved);
    // Unsave on A → B.
    a.e.set_channel_saved("chan-1", "row-1", false).unwrap();
    a.sync(OwnSlot::Saves).await;
    b.sync(OwnSlot::Saves).await;
    assert!(b.e.channel_saved_ids("chan-1").is_empty());
    assert!(!b.e.with_store(|s| repo::sweep_candidates(s.conn(), None, "z")).unwrap().iter().find(|r| r.id == "row-1").unwrap().saved);
    // Unsafe ids are refused at the door.
    assert!(a.e.set_channel_saved("../c", "row-1", true).is_err());
}

// ── notes ──────────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn notes_sync_edit_and_delete_and_the_server_never_sees_one() {
    let (server, a, b) = two();
    assert!(a.e.set_note("friend-1", "met at the LAN party").unwrap());
    a.sync(OwnSlot::Notes).await;
    b.sync(OwnSlot::Notes).await;
    assert_eq!(b.e.note("friend-1"), "met at the LAN party");
    assert!(!contains(&slot_bytes(&server, "me", "profile_notes"), "LAN party"));

    // B edits; A takes the newer text.
    assert!(b.e.set_note("friend-1", "owes me a game").unwrap());
    b.sync(OwnSlot::Notes).await;
    a.sync(OwnSlot::Notes).await;
    assert_eq!(a.e.note("friend-1"), "owes me a game");

    // A deletes; the tombstone beats B's stale copy and B converges to "no note".
    assert!(a.e.set_note("friend-1", "").unwrap());
    a.sync(OwnSlot::Notes).await;
    b.sync(OwnSlot::Notes).await;
    assert_eq!(b.e.note("friend-1"), "");

    // Invalid text is refused, not truncated.
    assert!(!a.e.set_note("friend-1", &"x".repeat(300)).unwrap());
    assert!(!a.e.set_note("../evil", "hi").unwrap());
}

// ── GIFs ───────────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn saved_gifs_sync_files_with_their_keys_and_klipy_references_as_metadata_only() {
    let (server, a, b) = two();
    let bytes = gif(1);
    let f = a.e.add_saved_gif_file(&bytes, Some("cat.gif")).unwrap();
    a.e.set_gif_saved(&klipy_gif("happy-dance-KLx9"), true).unwrap();
    // Saving the same bytes again returns the existing entry.
    assert_eq!(a.e.add_saved_gif_file(&bytes, None).unwrap().id, f.id);
    assert_eq!(a.e.saved_gif_files().len(), 1);

    a.sync(OwnSlot::Gifs).await;
    b.sync(OwnSlot::Gifs).await;

    // The file arrived intact and is readable on B.
    let (got, mime) = b.e.saved_gif_bytes(&f.id).unwrap();
    assert_eq!(got, bytes);
    assert_eq!(mime, "image/gif");
    assert_eq!(b.e.saved_gif_files()[0].label.as_deref(), Some("cat.gif"));
    // The KLIPY reference arrived as a reference...
    let saved = b.e.saved_gifs();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].1.slug, "happy-dance-KLx9");
    // ...and KLIPY never produced a stored byte on either device: exactly one sealed file (the local GIF).
    assert_eq!(gif_files_on_disk(&a).len(), 1);
    assert_eq!(gif_files_on_disk(&b).len(), 1);
    assert_eq!(all_files_under(&b.dir).len(), 1);

    // On the wire: the server can read neither the GIF nor its label nor the reference.
    let blob = slot_bytes(&server, "me", "gif_library");
    assert!(blob.starts_with(b"CLGIF1"));
    assert!(!contains(&blob, "cat.gif") && !contains(&blob, "klipy.com") && !contains(&blob, "GIF89a"));
    // Inspect the plaintext payload with B's keys: the reference has no key and no file.
    let payload = open_blob(&b, &blob, "CLGIF1", "gif_library").await;
    assert_eq!(payload["v"], 1);
    assert_eq!(payload["entries"].as_array().unwrap().len(), 2);
    assert_eq!(payload["keys"].as_object().unwrap().len(), 1, "no key for the reference");
    assert_eq!(payload["files"].as_object().unwrap().len(), 1, "no bytes for the reference");
    let kl = payload["entries"].as_array().unwrap().iter().find(|e| e["source"] == "klipy").unwrap();
    assert_eq!(kl["fileName"], "klipy-ref");
    assert!(payload["keys"].get(kl["id"].as_str().unwrap()).is_none() && payload["files"].get(kl["id"].as_str().unwrap()).is_none());
}

#[tokio::test]
async fn removing_a_saved_gif_on_one_device_removes_it_and_its_file_on_the_other() {
    let (_server, a, b) = two();
    let f = a.e.add_saved_gif_file(&gif(2), None).unwrap();
    a.e.set_gif_saved(&klipy_gif("slug-one"), true).unwrap();
    a.sync(OwnSlot::Gifs).await;
    b.sync(OwnSlot::Gifs).await;
    assert_eq!(gif_files_on_disk(&b).len(), 1);

    b.e.remove_saved_gif(&f.id).unwrap();
    b.e.set_gif_saved(&klipy_gif("slug-one"), false).unwrap();
    assert!(gif_files_on_disk(&b).is_empty(), "the file goes with the entry");
    b.sync(OwnSlot::Gifs).await;
    a.sync(OwnSlot::Gifs).await;
    assert!(a.e.saved_gif_files().is_empty() && gif_files_on_disk(&a).is_empty());
    assert!(a.e.saved_gifs().is_empty());
    // The tombstones are in the ledger, so a stale device cannot resurrect either.
    assert!(a.e.with_store(|s| cl_store::own::gif_ledger_all(s.conn())).unwrap().len() >= 2);
}

#[tokio::test]
async fn the_same_klipy_gif_saved_on_two_devices_shows_once_and_unsaves_everywhere() {
    let (_server, a, b) = two();
    a.e.set_gif_saved(&klipy_gif("dup-slug"), true).unwrap();
    b.e.set_gif_saved(&klipy_gif("dup-slug"), true).unwrap();
    a.sync(OwnSlot::Gifs).await;
    b.sync(OwnSlot::Gifs).await;
    a.sync(OwnSlot::Gifs).await;
    // Two entries (each device minted an id), one tile.
    let raw: Vec<Value> = serde_json::from_str(&a.e.setting("gif.saved").unwrap()).unwrap();
    assert_eq!(raw.len(), 2);
    assert_eq!(a.e.saved_gifs().len(), 1);
    a.e.set_gif_saved(&klipy_gif("dup-slug"), false).unwrap();
    assert!(a.e.saved_gifs().is_empty());
    assert_eq!(serde_json::from_str::<Vec<Value>>(&a.e.setting("gif.saved").unwrap()).unwrap().len(), 0, "every synced duplicate went");
    a.sync(OwnSlot::Gifs).await;
    b.sync(OwnSlot::Gifs).await;
    assert!(b.e.saved_gifs().is_empty());
}

#[tokio::test]
async fn a_snapshot_whose_file_does_not_open_is_dropped_whole_and_never_becomes_a_deletion() {
    let (server, a, b) = two();
    a.e.add_saved_gif_file(&gif(3), None).unwrap();
    a.sync(OwnSlot::Gifs).await;
    // Corrupt the file inside the payload (valid container, wrong sealed bytes), as another device could.
    let mut payload = open_blob(&b, &slot_bytes(&server, "me", "gif_library"), "CLGIF1", "gif_library").await;
    let id = payload["entries"][0]["id"].as_str().unwrap().to_owned();
    payload["files"][&id] = json!(cl_crypto::encoding::b64(&[9u8; 64]));
    let remote = gifs::decode_payload(&payload.to_string()).unwrap();
    let applied = <gifs::Gifs as SlotKind>::apply(&b.e, remote).unwrap();
    assert!(!applied.changed, "nothing was merged");
    assert!(b.e.saved_gif_files().is_empty());
    assert!(gif_files_on_disk(&b).is_empty());
    assert!(b.e.with_store(|s| cl_store::own::gif_ledger_all(s.conn())).unwrap().is_empty(), "no ledger stamp without an entry");
}

// ── My Emojis ──────────────────────────────────────────────────────────────────────────────

#[tokio::test]
async fn my_emojis_sync_images_renames_order_and_removal() {
    let (server, a, b) = two();
    let heart = a.e.add_my_emoji("heart", &png(1)).unwrap();
    let star = a.e.add_my_emoji("Star", &png(2)).unwrap();
    assert_eq!(star.name, "star", "names are stored lowercase");
    assert_eq!(a.e.add_my_emoji("heart2", &png(1)).unwrap().id, heart.id, "same bytes, same emoji");
    assert!(a.e.add_my_emoji("heart", &png(3)).is_err(), "duplicate name");
    assert!(a.e.add_my_emoji("bad name", &png(4)).is_err());
    assert!(a.e.add_my_emoji("svg", b"<svg onload=alert(1)/>").is_err(), "not an image we accept");
    assert!(a.e.add_my_emoji("big", &[vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a], vec![0u8; 256 * 1024]].concat()).is_err(), "over 256 KB");

    a.sync(OwnSlot::Emojis).await;
    b.sync(OwnSlot::Emojis).await;
    assert_eq!(b.e.my_emojis().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["heart", "star"]);
    assert_eq!(b.e.my_emoji_bytes(&heart.id).unwrap(), (png(1), "image/png".to_string()));
    let blob = slot_bytes(&server, "me", "personal_emojis");
    assert!(blob.starts_with(b"CLEMJ1") && !contains(&blob, "heart") && !contains(&blob, "pretend-png"));
    // Sealed on disk: the plaintext image is nowhere in B's storage.
    for p in all_files_under(&b.dir) {
        assert!(!contains(&std::fs::read(p).unwrap(), "pretend-png"));
    }

    // B renames and reorders; A follows.
    b.e.rename_my_emoji(&star.id, "shiny").unwrap();
    b.e.move_my_emoji(&star.id, 0).unwrap();
    b.sync(OwnSlot::Emojis).await;
    a.sync(OwnSlot::Emojis).await;
    assert_eq!(a.e.my_emojis().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["shiny", "heart"]);

    // A removes one; B loses it and its file.
    a.e.remove_my_emoji(&heart.id).unwrap();
    a.sync(OwnSlot::Emojis).await;
    b.sync(OwnSlot::Emojis).await;
    assert_eq!(b.e.my_emojis().len(), 1);
    assert!(b.e.my_emoji_bytes(&heart.id).is_err());
    assert_eq!(all_files_under(&b.dir.join("own").join("emojis")).len(), 1);
}

#[tokio::test]
async fn an_emoji_whose_bytes_do_not_hash_to_its_id_is_never_stored() {
    let (server, a, b) = two();
    let e = a.e.add_my_emoji("good", &png(5)).unwrap();
    a.sync(OwnSlot::Emojis).await;
    let mut payload = open_blob(&b, &slot_bytes(&server, "me", "personal_emojis"), "CLEMJ1", "personal_emojis").await;
    payload["files"][&e.id] = json!(cl_crypto::encoding::b64(&png(99))); // a different image under the same id
    let applied = <emojis::Emojis as SlotKind>::apply(&b.e, emojis::decode_payload(&payload.to_string()).unwrap()).unwrap();
    assert!(!applied.changed);
    assert!(b.e.my_emojis().is_empty());
    assert!(all_files_under(&b.dir).is_empty());
}

#[tokio::test]
async fn the_entrance_sound_rides_through_an_emoji_publish_untouched() {
    let (server, a, b) = two();
    a.e.add_my_emoji("keep", &png(6)).unwrap();
    // Pretend a desktop wrote a snapshot with its sound in it, and this device pulled it.
    let sound = json!({ "v": 1, "id": "abc123", "at": 77, "durationMs": 900, "b64": "AAAA" });
    let remote = emojis::decode_payload(&json!({ "v": 1, "entries": [], "tombstones": {}, "files": {}, "entranceSound": sound }).to_string()).unwrap();
    <emojis::Emojis as SlotKind>::apply(&a.e, remote).unwrap();
    a.e.own_sync_changed(OwnSlot::Emojis);
    a.sync(OwnSlot::Emojis).await;
    let payload = open_blob(&b, &slot_bytes(&server, "me", "personal_emojis"), "CLEMJ1", "personal_emojis").await;
    assert_eq!(payload["entranceSound"], sound, "a phone publishing emojis does not erase a desktop's sound");
}

// ── the transport and its trust rules ──────────────────────────────────────────────────────

/// A stranger (another account) writes a saves snapshot wrapped to B's REAL prekeys into B's slot.
#[tokio::test]
async fn a_snapshot_from_another_account_is_never_merged() {
    let (server, _a, b) = two();
    let stranger = device(&server, "stranger", "dev-x", true);
    let evil = saves::build_payload(&saves::parse_payload(r#"{"v":1,"conversation":{"pins":{"c":["planted"]},"ledger":{"c":{"planted":99999999999999}}},"channel":{}}"#).unwrap(), 1);
    let b_bundle = {
        let d = server.devices.lock().unwrap();
        let rec = d.iter().find(|x| x.device_id == "dev-b").unwrap();
        RecipientDevice { device_id: rec.device_id.clone(), identity_pub_b64: rec.identity_pub.clone(), spk_pub_b64: rec.spk_pub.clone(), spk_sig_b64: rec.spk_sig.clone(), otp: None }
    };
    let key = cl_crypto::blob::generate_file_key();
    let body = cl_crypto::blob::encrypt_with_key(key.as_ref(), evil.as_bytes()).unwrap();
    let id = stranger.e.identity().unwrap();
    let idpub = cl_crypto::encoding::b64(id.verifying_key().as_bytes());
    let sender = cl_crypto::envelope::SenderIdentity { signing_key: &id, identity_pub_b64: &idpub, user_id: "stranger", device_id: Some("dev-x") };
    let env = envelope::encrypt_for_devices(&json!({ "k": cl_crypto::encoding::b64(key.as_ref()) }).to_string(), &sender, &[b_bundle], None).unwrap();
    b.net.slot_upload("personal_saves", slot::frame("CLSAV1", &env.envelope_b64, &body)).await.unwrap();
    let uploads = *server.uploads.lock().unwrap();

    b.sync(OwnSlot::Saves).await;
    assert!(b.e.with_store(|s| repo::all_pins(s.conn())).unwrap().is_empty(), "nothing planted was merged");
    let view: Value = serde_json::from_str(&b.e.meta("own_sync:view:personal_saves").unwrap().unwrap()).unwrap();
    assert!(view["state"].is_null(), "recorded as unreadable");
    assert_eq!(*server.uploads.lock().unwrap(), uploads, "and B did not republish over a slot it never read");
}

#[tokio::test]
async fn same_user_id_but_an_unregistered_identity_key_is_refused() {
    let server = Arc::new(Server::default());
    let b = device(&server, "me", "dev-b", true);
    let evil = device(&server, "me", "dev-evil", false); // the server has no such device of mine
    let b_bundle = {
        let d = server.devices.lock().unwrap();
        let rec = d.iter().find(|x| x.device_id == "dev-b").unwrap();
        RecipientDevice { device_id: rec.device_id.clone(), identity_pub_b64: rec.identity_pub.clone(), spk_pub_b64: rec.spk_pub.clone(), spk_sig_b64: rec.spk_sig.clone(), otp: None }
    };
    let key = cl_crypto::blob::generate_file_key();
    let payload = notes::build_payload(&notes::sanitize(&json!({ "victim": { "text": "planted", "at": 5 } })), 1);
    let body = cl_crypto::blob::encrypt_with_key(key.as_ref(), payload.as_bytes()).unwrap();
    let id = evil.e.identity().unwrap();
    let idpub = cl_crypto::encoding::b64(id.verifying_key().as_bytes());
    let sender = cl_crypto::envelope::SenderIdentity { signing_key: &id, identity_pub_b64: &idpub, user_id: "me", device_id: Some("dev-evil") };
    let env = envelope::encrypt_for_devices(&json!({ "k": cl_crypto::encoding::b64(key.as_ref()) }).to_string(), &sender, &[b_bundle], None).unwrap();
    b.net.slot_upload("profile_notes", slot::frame("CLNOT1", &env.envelope_b64, &body)).await.unwrap();
    b.sync(OwnSlot::Notes).await;
    assert_eq!(b.e.note("victim"), "", "decrypts, but the sender is not one of my registered devices");
}

#[tokio::test]
async fn garbage_truncated_and_foreign_slot_blobs_change_nothing() {
    let (_server, a, _b) = two();
    a.e.set_note("u", "keep").unwrap();
    let mut events = a.e.subscribe();
    let bad_blobs: Vec<Vec<u8>> = vec![
        vec![0u8; 3],
        b"CLNOT1".to_vec(),
        b"CLNOT1\x00\x00\x00\x05{}".to_vec(),
        b"CLSAV1\x00\x00\x00\x02{}".to_vec(),
        [b"CLNOT1".to_vec(), vec![0xff; 4096]].concat(),
        vec![b'x'; 100_000],
    ];
    for bad in bad_blobs {
        a.net.slot_upload("profile_notes", bad).await.unwrap();
        a.sync(OwnSlot::Notes).await;
        assert_eq!(a.e.note("u"), "keep");
    }
    let mut saw_diag = false;
    while let Ok(ev) = events.try_recv() {
        saw_diag |= matches!(ev, EngineEvent::Diagnostic(d) if d.contains("pull failed"));
    }
    assert!(saw_diag, "a bad blob is reported as a diagnostic, never silently trusted");
}

#[tokio::test]
async fn a_single_device_account_uploads_nothing_and_spends_no_prekeys() {
    let server = Arc::new(Server::default());
    let a = device(&server, "me", "only", true);
    a.e.set_note("u", "private").unwrap();
    a.sync_all().await;
    assert_eq!(*server.uploads.lock().unwrap(), 0, "a blob nobody else can read is not uploaded");
    assert_eq!(*server.prekey_bundle_calls.lock().unwrap(), 0, "and the claiming prekey_bundle call is never made");
}

#[tokio::test]
async fn an_idle_sync_publishes_nothing_and_a_new_device_is_caught_by_anti_entropy() {
    let server = Arc::new(Server::default());
    let a = device(&server, "me", "dev-a", true);
    let b = device(&server, "me", "dev-b", true);
    a.e.set_note("u", "hello").unwrap();
    a.sync(OwnSlot::Notes).await;
    let uploads = *server.uploads.lock().unwrap();
    // Nothing changed anywhere: more syncs publish nothing.
    a.sync(OwnSlot::Notes).await;
    b.sync(OwnSlot::Notes).await;
    b.sync(OwnSlot::Notes).await;
    assert_eq!(*server.uploads.lock().unwrap(), uploads);
    assert_eq!(b.e.note("u"), "hello");

    // A third device joins. It is not in the snapshot's envelope, so it cannot read it yet.
    let c = device(&server, "me", "dev-c", true);
    c.sync(OwnSlot::Notes).await;
    assert_eq!(c.e.note("u"), "");
    let view: Value = serde_json::from_str(&c.e.meta("own_sync:view:profile_notes").unwrap().unwrap()).unwrap();
    assert!(view["state"].is_null());
    // A's next sync notices a current device is neither addressed nor the publisher and republishes.
    a.sync(OwnSlot::Notes).await;
    assert_eq!(*server.uploads.lock().unwrap(), uploads + 1);
    c.sync(OwnSlot::Notes).await;
    assert_eq!(c.e.note("u"), "hello", "the new device reads it after the republish");
    // C does not republish over a slot it has just read.
    assert_eq!(*server.uploads.lock().unwrap(), uploads + 1);
}

#[tokio::test]
async fn a_snapshot_can_be_read_again_after_losing_the_view_because_the_content_key_is_remembered() {
    let (_server, a, b) = two();
    a.e.set_note("u", "again").unwrap();
    a.sync(OwnSlot::Notes).await;
    b.sync(OwnSlot::Notes).await;
    assert_eq!(b.e.note("u"), "again");
    // Lose the bookkeeping and the data (a crash between "decrypted" and "applied").
    b.e.with_store(|s| {
        repo::meta_delete(s.conn(), "own_sync:view:profile_notes").unwrap();
        cl_store::own::note_delete(s.conn(), "u").unwrap();
    });
    b.sync(OwnSlot::Notes).await;
    assert_eq!(b.e.note("u"), "again", "the one-time envelope is not needed twice");
}

#[tokio::test]
async fn a_failed_network_is_an_error_not_a_deletion_and_the_change_stays_pending() {
    struct Down;
    impl Transport for Down {
        async fn slot_meta(&self, _: &str) -> Result<Option<String>> { Err(SyncError::State("offline".into())) }
        async fn slot_download(&self, _: &str) -> Result<Option<Vec<u8>>> { Err(SyncError::State("offline".into())) }
        async fn slot_upload(&self, _: &str, _: Vec<u8>) -> Result<()> { Err(SyncError::State("offline".into())) }
        async fn own_identities(&self) -> Result<Option<Vec<OwnIdentity>>> { Err(SyncError::State("offline".into())) }
        async fn own_devices(&self) -> Result<Vec<RecipientDevice>> { Err(SyncError::State("offline".into())) }
    }
    let (server, a, _b) = two();
    a.e.add_saved_gif_file(&gif(7), None).unwrap();
    a.e.set_note("u", "offline note").unwrap();
    a.e.run_own_slot_with(OwnSlot::Gifs, false, &Down).await;
    a.e.run_own_slot_with(OwnSlot::Notes, false, &Down).await;
    assert_eq!(a.e.saved_gif_files().len(), 1);
    assert_eq!(a.e.note("u"), "offline note");
    // The change is still pending: the next working sync publishes it.
    a.e.run_own_slot_with(OwnSlot::Notes, false, &a.net).await;
    assert!(slot_bytes(&server, "me", "profile_notes").starts_with(b"CLNOT1"));
}

#[test]
fn scheduling_without_a_runtime_only_marks_the_slot_dirty() {
    let server = Arc::new(Server::default());
    let a = device(&server, "me", "dev-a", true);
    a.e.own_sync_changed(OwnSlot::Notes);
    assert!(a.e.own_sync.slots.lock().unwrap()[OwnSlot::Notes as usize].dirty);
    assert_eq!(OwnSlot::ALL.map(OwnSlot::name), ["personal_saves", "gif_library", "personal_emojis", "profile_notes", "achievements", "server_rail", "card_styles", "themes", "mutes", "personal_stickers"]);
}

// ── personal emojis inside messages (crate::personal_emoji) ──────────────────────────────────

#[tokio::test]
async fn personal_emojis_ride_in_messages_and_land_in_the_received_cache() {
    let (_server, a, b) = two();
    let heart = a.e.add_my_emoji("heart", &png(7)).unwrap();
    let token = format!("<:heart:{}>", heart.id);

    // Typed `:heart:` resolves to A's emoji (not the standard ❤️); `:smile:` still converts.
    assert_eq!(a.e.outgoing_text("hi :heart: :smile:"), format!("hi {token} 😄"));
    let id = a.e.send_text("c", "hi :heart:").unwrap();
    let queued: Vec<String> = a.e.with_store(|s| cl_store::repo::outbox_due(s.conn(), i64::MAX)).unwrap().into_iter().map(|o| o.content_json).collect();
    assert_eq!(queued.len(), 1);
    assert!(queued[0].contains(&token) && !queued[0].contains("personal_emojis"), "the outbox never holds the bytes");
    let row = a.e.with_store(|s| cl_store::repo::message(s.conn(), &id)).unwrap().unwrap();
    assert!(!row.content_json.contains("personal_emojis"));

    // On the wire: one payload entry with the image.
    let wire: Value = serde_json::from_str(&a.e.attach_personal_emojis(&queued[0])).unwrap();
    let p = wire["personal_emojis"].as_array().unwrap();
    assert_eq!(p.len(), 1);
    assert_eq!((p[0]["id"].as_str().unwrap(), p[0]["name"].as_str().unwrap(), p[0]["mime"].as_str().unwrap()), (heart.id.as_str(), "heart", "image/png"));
    // Reactions and edits carry it the same way; content without tokens is untouched.
    let r = a.e.attach_personal_emojis(&json!({"type":"reaction","target_id":"t","emoji":token,"action":"add"}).to_string());
    assert!(r.contains("bytes_b64"));
    let plain = json!({"type":"text","text":"no emoji"}).to_string();
    assert_eq!(a.e.attach_personal_emojis(&plain), plain);

    // B (no such emoji in its library) receives it: stripped, verified, cached, renderable.
    assert!(b.e.personal_emoji_image(&heart.id).is_none());
    let mut got = wire.clone();
    assert!(b.e.take_personal_emojis(&mut got));
    assert!(got.get("personal_emojis").is_none());
    assert_eq!(b.e.personal_emoji_image(&heart.id), Some((png(7), "image/png".to_string())));
    assert!(b.e.my_emojis().is_empty(), "received emojis never join My Emojis");
    // Sealed on disk.
    for f in all_files_under(&b.dir) {
        assert!(!contains(&std::fs::read(f).unwrap(), "pretend-png"));
    }

    // Forged: bytes that do not hash to the id, or an id the text does not use, are dropped.
    let other = png(8);
    let mut forged = json!({"type":"text","text": format!("x <:evil:{}>", cl_crate_id(&png(9))),
        "personal_emojis":[{"id": cl_crate_id(&png(9)), "name":"evil","mime":"image/png","animated":false,"bytes_b64": cl_crypto::encoding::b64(&other)},
                           {"id": cl_crate_id(&other), "name":"unused","mime":"image/png","animated":false,"bytes_b64": cl_crypto::encoding::b64(&other)}]});
    assert!(b.e.take_personal_emojis(&mut forged));
    assert!(b.e.personal_emoji_image(&cl_crate_id(&png(9))).is_none());
    assert!(b.e.personal_emoji_image(&cl_crate_id(&other)).is_none());
}

fn cl_crate_id(bytes: &[u8]) -> String {
    crate::own_sync::emojis::id_from_bytes(bytes)
}

// ── server emojis + #channel refs on channel sends (crate::server_emoji, crate::channel_refs) ──

#[tokio::test]
async fn channel_sends_carry_server_emoji_tokens_and_channel_refs() {
    use crate::server_emoji::ServerEmoji;
    use crate::servers::{Channel, Server, ServerLayout};
    let (_server, a, _b) = two();
    let (sid, cid) = ("s1", "ch1");
    a.e.cache_put_pub("servers_cache_v1", &vec![Server { server_id: sid.into(), name: "S".into(), ..Default::default() }]).unwrap();
    a.e.cache_put_pub(&format!("server_layout_v1:{sid}"), &ServerLayout { categories: vec![], channels: vec![
        Channel { channel_id: cid.into(), server_id: sid.into(), kind: "text".into(), name: "general".into(), my_permissions: (65536u64 | (1 << 17)).to_string() /* VIEW + SEND_MESSAGES */, ..Default::default() },
    ], ..Default::default() }).unwrap();
    a.e.cache_put_pub(&format!("server_emojis_v1:{sid}"), &vec![
        ServerEmoji { emoji_id: "e1".into(), server_id: sid.into(), name: "party".into(), attachment_id: "a1".into(), key_b64: "k".into(), nonce_b64: "n".into(), animated: false },
    ]).unwrap();
    let heart = a.e.add_my_emoji("heart", &png(9)).unwrap();

    crate::channel_refs::note_pick(cid, "memes", "c2");
    crate::channel_refs::note_pick(cid, "removed", "c3");
    // A server emoji resolves in its own server's channel; My Emojis still win a name clash.
    let sent = a.e.outgoing_text_in(cid, ":party: :heart: :nope:");
    assert_eq!(sent, format!("<:party:e1> <:heart:{}> :nope:", heart.id));
    // In a DM (not a channel of any known server) the server emoji does not resolve.
    assert_eq!(a.e.outgoing_text_in("some-dm", ":party:"), ":party:");

    let id = a.e.send_text(cid, "hi :party: #memes and #general").unwrap();
    let queued = a.e.with_store(|s| cl_store::repo::outbox_due(s.conn(), i64::MAX)).unwrap();
    let c: Value = serde_json::from_str(&queued.iter().find(|o| o.id == id).unwrap().content_json).unwrap();
    assert_eq!(c["text"], "hi <:party:e1> #memes and #general");
    // Only picked names still in the text go out; the stale pick (`#removed`) and the unpicked
    // `#general` do not. The picks are spent by the send.
    assert_eq!(c["channel_refs"], json!([{ "id": "c2", "name": "memes" }]));
    assert!(crate::channel_refs::peek_picks(cid).is_empty());

    // The edit carries the COMPLETE new set: the message's own ref is re-seeded, a new pick joins.
    crate::channel_refs::note_pick(cid, "general", "ch1");
    a.e.edit_message(&id, "hi #memes and #general").unwrap();
    let queued = a.e.with_store(|s| cl_store::repo::outbox_due(s.conn(), i64::MAX)).unwrap();
    let edit: Value = queued.iter().filter_map(|o| serde_json::from_str::<Value>(&o.content_json).ok()).find(|v| v["type"] == "edit").unwrap();
    assert_eq!(edit["channel_refs"], json!([{ "id": "c2", "name": "memes" }, { "id": "ch1", "name": "general" }]));
    let row = a.e.with_store(|s| cl_store::repo::message(s.conn(), &id)).unwrap().unwrap();
    let stored: Value = serde_json::from_str(&row.content_json).unwrap();
    assert_eq!(stored["channel_refs"].as_array().unwrap().len(), 2);
    // An edit that drops every link drops the field.
    a.e.edit_message(&id, "no links now").unwrap();
    let row = a.e.with_store(|s| cl_store::repo::message(s.conn(), &id)).unwrap().unwrap();
    assert!(serde_json::from_str::<Value>(&row.content_json).unwrap().get("channel_refs").is_none());
}

// ── legacy `channel:system_event` ephemeral lines (crate::system_rows) ──

#[tokio::test]
async fn legacy_system_event_is_an_ephemeral_line_the_persisted_row_supersedes() {
    let (_server, a, _b) = two();
    let count = |e: &Engine, like: &str| -> i64 {
        e.with_store(|s| s.conn().query_row(&format!("SELECT COUNT(*) FROM messages WHERE conversation_id = 'ch1' AND id {like} 'legacy-sys:%'"), [], |r| r.get(0))).unwrap()
    };
    let legacy = json!({ "channel_id": "ch1", "event_type": "member_join", "user_id": "u9", "created_at": "2026-11-13T10:00:00.000Z" });
    a.e.on_legacy_system_event(&legacy);
    a.e.on_legacy_system_event(&legacy); // same push twice: one row
    assert_eq!(count(&a.e, "LIKE"), 1);
    // The persisted twin, 3 s later, supersedes it.
    assert!(a.e.store_system_row("ch1", "persisted-1", "2026-11-13T10:00:03.000Z",
        &json!({ "system_event": "member_join", "system_subject_user_id": "u9" })));
    assert_eq!(count(&a.e, "LIKE"), 0);
    // And a legacy line whose persisted row is already there is not added.
    a.e.on_legacy_system_event(&legacy);
    assert_eq!(count(&a.e, "LIKE"), 0);
    // 6 s apart is a different occurrence.
    a.e.on_legacy_system_event(&json!({ "channel_id": "ch1", "event_type": "member_join", "user_id": "u9", "created_at": "2026-11-13T10:00:09.000Z" }));
    assert_eq!(count(&a.e, "LIKE"), 1);
    // Malformed is dropped, never coerced; a restart clears the lines.
    a.e.on_legacy_system_event(&json!({ "channel_id": "ch1", "event_type": "member_dance", "user_id": "u9", "created_at": "2026-11-13T10:00:00.000Z" }));
    assert_eq!(count(&a.e, "LIKE"), 1);
    a.e.purge_ephemeral_rows();
    assert_eq!(count(&a.e, "LIKE"), 0);
}


// ── achievements (CLACH1) ──────────────────────────────────────────────────────────────────

fn msgs_total(d: &Dev) -> f64 {
    let snap = d.e.ach_snapshot_at(0);
    snap["items"].as_array().unwrap().iter().find(|i| i["id"] == "msgs-5000").unwrap()["current"].as_f64().unwrap()
}

#[tokio::test]
async fn achievement_progress_converges_between_devices_without_double_counting() {
    let (server, a, b) = two();
    let t = 1_794_000_000_000i64;
    for i in 0..3 { a.e.ach_note_message_at(None, t + i); }
    for i in 0..2 { b.e.ach_note_message_at(Some("srv-1"), t + i); }
    a.sync(OwnSlot::Achievements).await;
    b.sync(OwnSlot::Achievements).await;
    assert_eq!(msgs_total(&b), 5.0, "b merged a's three with its own two");
    b.sync(OwnSlot::Achievements).await;
    a.sync(OwnSlot::Achievements).await;
    assert_eq!(msgs_total(&a), 5.0, "a picked up b's two");
    // Syncing again, in any order, changes nothing.
    for _ in 0..3 { a.sync(OwnSlot::Achievements).await; b.sync(OwnSlot::Achievements).await; }
    assert_eq!((msgs_total(&a), msgs_total(&b)), (5.0, 5.0));
    assert_eq!(a.e.ach_state(), b.e.ach_state());
    assert_eq!(a.e.ach_state().servers, vec!["srv-1".to_string()], "the server id set merged");
    // The server only ever holds the sealed blob: no counter, id or device name in the clear.
    let blob = slot_bytes(&server, "me", "achievements");
    assert!(blob.starts_with(b"CLACH1"));
    for needle in ["messages", "srv-1", "dev-a", "voiceMs", "devices"] {
        assert!(!contains(&blob, needle), "{needle} must not be readable by the server");
    }
}

#[tokio::test]
async fn an_unlock_on_one_device_reaches_the_other_and_is_not_announced_twice() {
    let (_server, a, b) = two();
    a.e.ach_set_context(None, false, 0);
    b.e.ach_set_context(None, false, 0);
    let t = 1_794_000_000_000i64;
    for i in 0..10 { a.e.ach_note_message_at(None, t + i); }
    assert_eq!(a.e.ach_take_unlocks(), vec!["msgs-10".to_string()], "a announces it once");
    assert!(a.e.ach_take_unlocks().is_empty());
    a.sync(OwnSlot::Achievements).await;
    b.sync(OwnSlot::Achievements).await;
    assert!(b.e.ach_state().unlocked.contains_key("msgs-10"), "the unlock synced");
    assert!(b.e.ach_take_unlocks().is_empty(), "b never toasts what a already earned");
}

#[tokio::test]
async fn merged_counters_earn_the_achievement_silently_on_the_receiving_device() {
    let (_server, a, b) = two();
    a.e.ach_set_context(None, false, 0);
    b.e.ach_set_context(None, false, 0);
    let t = 1_794_000_000_000i64;
    for i in 0..6 { a.e.ach_note_message_at(None, t + i); }
    for i in 0..6 { b.e.ach_note_message_at(None, t + i); }
    // Neither device alone has 10; together they do.
    assert!(a.e.ach_take_unlocks().is_empty() && b.e.ach_take_unlocks().is_empty());
    a.sync(OwnSlot::Achievements).await;
    b.sync(OwnSlot::Achievements).await;
    assert!(b.e.ach_state().unlocked.contains_key("msgs-10"), "recorded");
    assert!(b.e.ach_take_unlocks().is_empty(), "but synced-in progress never toasts");
}

#[tokio::test]
async fn signing_in_with_existing_progress_toasts_nothing_but_a_later_unlock_does() {
    let (_server, a, b) = two();
    let t = 1_794_000_000_000i64;
    // Another phone of the account has real history (12 messages, an egg).
    a.e.ach_set_context(None, false, 0);
    for i in 0..12 { a.e.ach_note_message_at(None, t + i); }
    a.e.ach_record_egg("konami");
    assert!(!a.e.ach_take_unlocks().is_empty(), "a earned them live, so it announced");
    a.sync(OwnSlot::Achievements).await;
    // A fresh phone signs in: the sync lands BEFORE and AFTER the account facts, an old account
    // (so age rules are satisfied), a customized profile.
    b.sync(OwnSlot::Achievements).await;
    let old = Some(t - 400 * 86_400_000);
    b.e.ach_set_context(old, true, 0);
    b.sync(OwnSlot::Achievements).await;
    b.e.ach_set_context(old, true, 0);
    b.e.ach_reevaluate();
    assert!(b.e.ach_state().unlocked.contains_key("msgs-10"), "adopted");
    assert!(b.e.ach_take_unlocks().is_empty(), "sign-in with existing progress never toasts");
    // A genuine unlock afterwards still does: verifying a safety number earns "Handshake" right now.
    assert!(!b.e.ach_state().unlocked.contains_key("verify-1"));
    b.e.ach_note_verified("peer-1");
    assert_eq!(b.e.ach_take_unlocks(), vec!["verify-1".to_string()], "a real new unlock toasts");
}

#[tokio::test]
async fn a_backup_restore_with_existing_progress_toasts_nothing() {
    let (_server, a, b) = two();
    let t = 1_794_000_000_000i64;
    a.e.ach_set_context(None, false, 0);
    for i in 0..12 { a.e.ach_note_message_at(None, t + i); }
    a.e.ach_record_egg("konami");
    let kv: serde_json::Map<String, Value> = a.e.ach_backup_kv().into_iter().collect();
    b.e.ach_backup_restore(&kv);
    b.e.ach_set_context(None, false, 0);
    assert!(b.e.ach_state().unlocked.contains_key("msgs-10"));
    assert!(b.e.ach_take_unlocks().is_empty(), "restored progress is adopted silently");
}

#[tokio::test]
async fn achievement_progress_survives_a_backup_restore_and_a_second_restore_adds_nothing() {
    let (_server, a, b) = two();
    let t = 1_794_000_000_000i64;
    for i in 0..4 { a.e.ach_note_message_at(None, t + i); }
    assert!(a.e.ach_record_egg("konami"));
    assert!(!a.e.ach_record_egg("konami"), "an egg is found once");
    assert!(!a.e.ach_record_egg("Not An Id"), "malformed ids are refused");
    // Desktop's registry keys, JSON-string values: what `backup_extras` writes into `kv`.
    let kv: serde_json::Map<String, Value> = a.e.ach_backup_kv().into_iter().collect();
    for k in ["cipherline_achievements_{uid}", "cipherline_egg_progress_{uid}"] { assert!(kv.contains_key(k), "{k}"); }
    b.e.ach_backup_restore(&kv);
    assert_eq!(msgs_total(&b), 4.0);
    assert_eq!(b.e.ach_snapshot_at(0)["eggs"]["count"], 1);
    b.e.ach_backup_restore(&kv);
    assert_eq!(msgs_total(&b), 4.0, "restoring the same backup twice does not double count");
    // A phone's own later progress is kept (merge, not overwrite).
    for i in 0..3 { b.e.ach_note_message_at(None, t + 10 + i); }
    b.e.ach_backup_restore(&kv);
    assert_eq!(msgs_total(&b), 7.0);
}

// ── custom entrance sound (own device storage + sync through the emoji slot) ───────────────

fn webm_sound(n: u8) -> Vec<u8> {
    [vec![0x1a, 0x45, 0xdf, 0xa3], vec![n; 300]].concat()
}

#[tokio::test]
async fn a_custom_entrance_sound_set_on_one_device_reaches_the_other_and_removal_wins() {
    let (server, a, b) = two();
    let bytes = webm_sound(1);
    let id = a.e.own_sound_set(&bytes, 900).unwrap();
    assert_eq!(a.e.own_sound().unwrap().id, id);
    assert_eq!(a.e.own_sound_bytes().unwrap(), bytes);
    assert!(a.e.own_sound_set(b"not a webm", 10).is_err(), "container check");
    assert!(a.e.own_sound_set(&[vec![0x1a, 0x45, 0xdf, 0xa3], vec![0; 70_000]].concat(), 10).is_err(), "64 KiB cap");
    a.e.own_sync_changed(OwnSlot::Emojis);
    a.sync(OwnSlot::Emojis).await;
    b.sync(OwnSlot::Emojis).await;
    let got = b.e.own_sound().expect("the other device has it");
    assert_eq!((got.id.as_str(), got.duration_ms), (id.as_str(), 900));
    assert_eq!(b.e.own_sound_bytes().unwrap(), bytes);
    // Shape = desktop's `entranceSound` transfer.
    let payload = open_blob(&b, &slot_bytes(&server, "me", "personal_emojis"), "CLEMJ1", "personal_emojis").await;
    assert_eq!(payload["entranceSound"]["id"], json!(id));
    assert_eq!(payload["entranceSound"]["b64"], json!(cl_crypto::encoding::b64(&bytes)));
    // Remove on B: a tombstone newer than A's copy, A follows.
    b.e.own_sound_remove().unwrap();
    b.e.own_sync_changed(OwnSlot::Emojis);
    b.sync(OwnSlot::Emojis).await;
    a.sync(OwnSlot::Emojis).await;
    assert!(a.e.own_sound().is_none() && a.e.own_sound_bytes().is_none());
}

// ── server_rail (CLRAIL1): monorepo docs/server-rail-sync.md ───────────────────────────────

fn servers(e: &Engine, ids: &[&str]) {
    let list: Vec<crate::servers::Server> = ids.iter().map(|id| crate::servers::Server { server_id: (*id).into(), ..Default::default() }).collect();
    e.cache_put_pub("servers_cache_v1", &list).unwrap();
}

#[tokio::test]
async fn rail_layout_round_trips_lww_and_never_echoes() {
    let (server, a, b) = two();
    servers(&a.e, &["server-one", "server-two", "server-three"]);
    servers(&b.e, &["server-one", "server-two", "server-three"]);
    // A user edit on A: s1 held on s3 → a folder. Stamped and published.
    assert!(a.e.rail_apply_drop("srv:server-one", Some("srv:server-three"), true, true).unwrap());
    a.sync(OwnSlot::Rail).await;
    let blob = slot_bytes(&server, "me", "server_rail");
    assert!(blob.starts_with(b"CLRAIL1"), "7-byte magic");
    assert!(!contains(&blob, "server-three") && !contains(&blob, "Folder"), "the server sees no layout");
    // B adopts it, with A's stamp, and does NOT republish (no echo).
    b.sync(OwnSlot::Rail).await;
    assert_eq!(b.e.setting(crate::server_life::RAIL_SETTING), a.e.setting(crate::server_life::RAIL_SETTING));
    assert_eq!(b.e.rail_snap().updated_at, a.e.rail_snap().updated_at);
    let uploads = *server.uploads.lock().unwrap();
    b.sync(OwnSlot::Rail).await;
    b.sync(OwnSlot::Rail).await;
    assert_eq!(*server.uploads.lock().unwrap(), uploads, "adopting is not a local change");
    // B edits: newer, published, A adopts.
    assert!(b.e.rail_apply_drop("srv:server-two", Some(&format!("fld:{}", folder_id(&b.e))), true, false).unwrap());
    b.sync(OwnSlot::Rail).await;
    a.sync(OwnSlot::Rail).await;
    assert_eq!(a.e.rail_layout(), b.e.rail_layout());
    assert_eq!(a.e.rail_layout().items.last(), Some(&crate::rail::RailItem::Server("server-two".into())));
}

fn folder_id(e: &Engine) -> String {
    e.rail_layout().items.iter().find_map(|i| match i { crate::rail::RailItem::Folder(f) => Some(f.id.clone()), _ => None }).unwrap()
}

#[tokio::test]
async fn rail_stale_snapshot_never_overwrites_newer_local() {
    let (_server, a, b) = two();
    servers(&a.e, &["s1", "s2"]);
    servers(&b.e, &["s1", "s2"]);
    a.e.rail_move_by("srv:s2", -1).unwrap();
    a.sync(OwnSlot::Rail).await;
    // B made its own edit LATER but has not synced: A's older snapshot must not replace it.
    b.e.set_setting(crate::server_life::RAIL_SETTING, Some(r#"{"v":2,"items":["s1","s2"]}"#)).unwrap();
    b.e.set_setting(own_rail::SYNC_TS_SETTING, Some(&(a.e.rail_snap().updated_at + 5000).to_string())).unwrap();
    b.sync(OwnSlot::Rail).await;
    assert_eq!(crate::rail::flatten_server_ids(&b.e.rail_layout()), vec!["s1", "s2"]);
    // …and B's newer layout wins on A after B publishes (anti-entropy: the slot is behind).
    b.sync(OwnSlot::Rail).await;
    a.sync(OwnSlot::Rail).await;
    assert_eq!(crate::rail::flatten_server_ids(&a.e.rail_layout()), vec!["s1", "s2"]);
}

#[tokio::test]
async fn rail_adopted_layout_is_stored_untrimmed_on_a_device_missing_a_server() {
    let (server, a, b) = two();
    servers(&a.e, &["s1", "s2", "s3"]);
    servers(&b.e, &["s1", "s2"]); // B is not in s3
    a.e.rail_move_by("srv:s3", -2).unwrap();
    a.sync(OwnSlot::Rail).await;
    b.sync(OwnSlot::Rail).await;
    // Drawn without s3, stored WITH it.
    assert_eq!(crate::rail::flatten_server_ids(&b.e.rail_layout()), vec!["s1", "s2"]);
    assert!(b.e.setting(crate::server_life::RAIL_SETTING).unwrap().contains("s3"));
    // B re-syncing (anti-entropy) publishes nothing that would drop s3 for everyone.
    let uploads = *server.uploads.lock().unwrap();
    b.sync(OwnSlot::Rail).await;
    assert_eq!(*server.uploads.lock().unwrap(), uploads);
    a.sync(OwnSlot::Rail).await;
    assert_eq!(crate::rail::flatten_server_ids(&a.e.rail_layout()), vec!["s3", "s1", "s2"]);
}

#[tokio::test]
async fn rail_a_layout_from_before_sync_only_seeds_an_empty_slot() {
    let (_server, a, b) = two();
    servers(&a.e, &["s1", "s2"]);
    servers(&b.e, &["s1", "s2"]);
    // Pre-feature layouts (no stamp) on both: A seeds the empty slot (updatedAt 1); B's equal stamp is a tie and keeps its own.
    a.e.set_setting(crate::server_life::RAIL_SETTING, Some(r#"{"v":2,"items":["s2","s1"]}"#)).unwrap();
    b.e.set_setting(crate::server_life::RAIL_SETTING, Some(r#"{"v":2,"items":["s1","s2"]}"#)).unwrap();
    assert_eq!(a.e.rail_snap().updated_at, 1);
    a.sync(OwnSlot::Rail).await;
    b.sync(OwnSlot::Rail).await;
    assert_eq!(crate::rail::flatten_server_ids(&b.e.rail_layout()), vec!["s1", "s2"]);
    // Any real edit beats it.
    a.e.rail_move_by("srv:s1", -1).unwrap();
    a.sync(OwnSlot::Rail).await;
    b.sync(OwnSlot::Rail).await;
    assert_eq!(crate::rail::flatten_server_ids(&b.e.rail_layout()), vec!["s1", "s2"]);
    assert_eq!(b.e.rail_snap().updated_at, a.e.rail_snap().updated_at);
}

/// docs/server-rail-sync.md §6: framing + AES-GCM with a placeholder envelope, byte for byte.
#[test]
fn rail_spec_test_vector_parses_and_decrypts() {
    let body = cl_crypto::encoding::from_hex("0202020202020202020202027cf4bf6b7066eddfa6bcd8a928c2a6f3d697ebded381bd41edb7d0cb48cb444f5b5d72561400d69b651429cbe90566498657b7a3c237ae04f11891c1114260eb56c8eac0cfae3f5253317e9acc3e06406612791b69ef55e8e30e36e77e23be7833376e7e1a311bf79747655d7fbdb0bb176ef93333e1cc94302fadc603e049921015285dfd967ec551bd79a56de95e92158c042359cda0c44032").unwrap();
    let env = "eyJ2IjozLCJ0ZXN0IjoidmVjdG9yLWVudmVsb3BlLXBsYWNlaG9sZGVyIn0=";
    let mut blob = cl_crypto::encoding::from_hex("434c5241494c31000000597b2276223a312c226b65795f656e76656c6f70655f623634223a2265794a32496a6f7a4c434a305a584e30496a6f69646d566a644739794c575675646d56736233426c4c58427359574e6c614739735a475679496e303d227d").unwrap();
    blob.extend_from_slice(&body);
    assert_eq!(blob.len(), 266);
    // Our framing writes exactly these bytes.
    assert_eq!(slot::frame(own_rail::MAGIC, env, &body), blob);
    let (e, b) = slot::parse_frame(own_rail::MAGIC, &blob).unwrap();
    assert_eq!(e, env);
    let plain = cl_crypto::blob::decrypt_with_key(&[1u8; 32], b).unwrap();
    let text = std::str::from_utf8(&plain).unwrap();
    assert_eq!(text, r#"{"v":1,"updatedAt":1800000000000,"layout":{"v":2,"items":["srv-a",{"id":"f1","name":"Games","color":"glow","servers":["srv-b","srv-c"]}]}}"#);
    let snap = own_rail::parse_payload(text, 1_800_000_000_000).unwrap();
    assert_eq!(own_rail::build_payload(&snap), text);
    // A 6-byte-magic reader would not accept it, and ours refuses a sibling's magic.
    assert!(slot::parse_frame("CLACH1", &blob).is_err());
}

// ── scheduling: interleavings, outages, restarts, triggers ─────────────────────────────────
//
// Tokio's clock is paused in these tests (`start_paused`): `sleep` advances it instantly when every
// task is idle, so "wait three seconds / ten minutes" costs nothing and is deterministic. The
// debounce, retry and poll timers go through the in-memory server (`wire`).

impl Dev {
    /// Route this engine's own timers (debounce, retry, poll) through the in-memory server.
    fn wire(&self) {
        *self.e.own_sync.test_net.lock().unwrap() = Some(self.net.clone());
    }
    fn dirty(&self, slot: OwnSlot) -> bool {
        self.e.own_sync.slots.lock().unwrap()[slot.index()].dirty
    }
}

async fn wait(ms: u64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
}

fn uploads(server: &Server) -> u32 {
    *server.uploads.lock().unwrap()
}

fn rail_order(e: &Engine) -> Vec<String> {
    crate::rail::flatten_server_ids(&e.rail_layout())
}

#[tokio::test(start_paused = true)]
async fn an_edit_made_during_an_in_flight_publish_is_published_afterwards_without_another_edit() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2", "s3"]); }
    a.wire();
    a.net.ctl.block_next_upload.store(true, Ordering::SeqCst);
    a.e.rail_move_by("srv:s3", -1).unwrap(); // [s1 s3 s2]
    wait(3_500).await; // the debounce fires; the upload parks inside the server
    a.net.ctl.entered.notified().await;
    a.e.rail_move_by("srv:s3", -1).unwrap(); // [s3 s1 s2] — made while the first publish is in the air
    a.net.ctl.release.notify_one();
    wait(20_000).await; // no further edit, no foreground, no poll: the second publish must still happen
    assert!(uploads(&server) >= 2, "the in-flight run published the first layout, a second run the later one");
    assert!(!a.dirty(OwnSlot::Rail));
    b.sync(OwnSlot::Rail).await;
    assert_eq!(rail_order(&b.e), vec!["s3", "s1", "s2"], "the device that never saw the edit mid-air has the LAST layout");
}

#[tokio::test(start_paused = true)]
async fn two_edits_inside_the_debounce_upload_once_with_the_last() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2", "s3"]); }
    a.wire();
    a.e.rail_move_by("srv:s3", -1).unwrap();
    wait(2_000).await;
    a.e.rail_move_by("srv:s3", -1).unwrap(); // re-arms the timer: 3 s from NOW
    wait(2_000).await;
    assert_eq!(uploads(&server), 0, "the first timer stood down");
    wait(2_000).await;
    assert_eq!(uploads(&server), 1, "one upload for the burst");
    b.sync(OwnSlot::Rail).await;
    assert_eq!(rail_order(&b.e), vec!["s3", "s1", "s2"]);
}

#[tokio::test(start_paused = true)]
async fn a_publish_that_fails_is_retried_with_back_off_until_it_lands() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2"]); }
    a.wire();
    a.e.own_sync_set_foreground(true);
    a.net.ctl.fail_uploads.store(2, Ordering::SeqCst);
    a.e.rail_move_by("srv:s2", -1).unwrap();
    wait(3_500).await; // debounce: first attempt fails
    assert_eq!((uploads(&server), a.dirty(OwnSlot::Rail)), (0, true), "failed, still pending");
    wait(15_000).await; // 15 s back-off: second attempt fails
    assert_eq!(uploads(&server), 0);
    wait(29_000).await;
    assert_eq!(uploads(&server), 0, "the second back-off is 30 s, not sooner");
    wait(2_000).await;
    assert_eq!(uploads(&server), 1, "third attempt lands");
    assert!(!a.dirty(OwnSlot::Rail));
    b.sync(OwnSlot::Rail).await;
    assert_eq!(rail_order(&b.e), vec!["s2", "s1"]);
}

#[tokio::test(start_paused = true)]
async fn a_failed_prekey_lookup_neither_drops_the_edit_nor_burns_it() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2"]); }
    a.wire();
    a.e.own_sync_set_foreground(true);
    a.net.ctl.fail_prekeys.store(1, Ordering::SeqCst);
    a.e.rail_move_by("srv:s2", -1).unwrap();
    wait(3_500).await;
    assert_eq!((uploads(&server), a.dirty(OwnSlot::Rail)), (0, true));
    wait(16_000).await;
    assert_eq!(uploads(&server), 1);
}

#[tokio::test(start_paused = true)]
async fn nothing_is_retried_in_the_background_and_the_foreground_publishes_at_once() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2"]); }
    a.wire();
    // Background: no `own_sync_set_foreground(true)`.
    a.net.ctl.fail_uploads.store(1, Ordering::SeqCst);
    a.e.rail_move_by("srv:s2", -1).unwrap();
    wait(3_500).await;
    wait(600_000).await; // ten minutes: not a single retry, not a single probe
    let metas_before = a.net.ctl.metas.load(Ordering::Relaxed);
    assert_eq!((uploads(&server), a.dirty(OwnSlot::Rail)), (0, true));
    wait(600_000).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), metas_before, "a backgrounded app does no network work for sync");
    // Foreground inside the one-a-minute focus gap: a pending edit still goes out immediately.
    a.e.own_sync.last_focus_ms.store(own_clock_ms(), Ordering::Relaxed);
    a.e.own_sync_on_foreground();
    wait(1_000).await;
    assert_eq!(uploads(&server), 1);
    b.sync(OwnSlot::Rail).await;
    assert_eq!(rail_order(&b.e), vec!["s2", "s1"]);
}

#[tokio::test(start_paused = true)]
async fn the_poll_probes_every_five_minutes_in_the_foreground_only_and_picks_up_the_other_device() {
    let (_server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2"]); }
    a.wire();
    a.e.own_sync_set_foreground(true);
    a.e.own_sync_set_foreground(true); // idempotent: still ONE loop
    b.e.rail_move_by("srv:s2", -1).unwrap();
    b.sync(OwnSlot::Rail).await;
    wait(POLL_MS - 1_000).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), 0, "nothing before the first tick");
    wait(2_000).await;
    assert_eq!(rail_order(&a.e), vec!["s2", "s1"], "the poll pulled B's layout without a focus or a connect");
    let one_tick = a.net.ctl.metas.load(Ordering::Relaxed);
    assert!(one_tick >= OwnSlot::ALL.len() as u32 && one_tick <= 2 * OwnSlot::ALL.len() as u32, "one probe per slot per tick, got {one_tick}");
    wait(POLL_MS).await;
    let two_ticks = a.net.ctl.metas.load(Ordering::Relaxed);
    assert!(two_ticks > one_tick && two_ticks <= one_tick + 2 * OwnSlot::ALL.len() as u32, "a second tick is one more round, not a second loop: {one_tick} -> {two_ticks}");
    // Backgrounded: the loop ends at its next tick and stays ended.
    a.e.own_sync_set_foreground(false);
    wait(POLL_MS * 2).await;
    let parked = a.net.ctl.metas.load(Ordering::Relaxed);
    wait(POLL_MS * 4).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), parked, "no probes after the app is backgrounded");
    // Foreground again restarts it.
    a.e.own_sync_set_foreground(true);
    wait(POLL_MS + 1_000).await;
    assert!(a.net.ctl.metas.load(Ordering::Relaxed) > parked);
}

#[tokio::test(start_paused = true)]
async fn a_poll_right_after_a_connect_pull_is_coalesced() {
    let (_server, a, _b) = two();
    a.wire();
    a.e.own_sync_set_foreground(true);
    wait(POLL_MS - 100_000).await;
    a.e.spawn_own_sync(); // a gateway connect, 100 s before the tick
    wait(1_000).await;
    let after_connect = a.net.ctl.metas.load(Ordering::Relaxed);
    wait(120_000).await; // the tick lands inside the half-interval since that pull
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), after_connect, "the tick was skipped: the pull was 100 s old");
}

#[tokio::test(start_paused = true)]
async fn opening_a_surface_pulls_its_slot_only_and_obeys_the_gap() {
    let (_server, a, _b) = two();
    a.wire();
    let m0 = a.net.ctl.metas.load(Ordering::Relaxed);
    // GIF picker opens: one probe (the Gifs slot), nothing for the other slots.
    a.e.own_sync_surface("gifs");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m0 + 1, "one slot meta probe for the GIF slot");
    // A double open inside the coalesce window is the same single probe.
    a.e.own_sync_surface("gifs");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m0 + 1);
    wait(5_000).await;
    a.e.own_sync_surface("gifs");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m0 + 2, "after the window a new open probes again");
    // Saves: a channel switch pulls, a second switch inside 30 s does not, one after 30 s does.
    let m1 = a.net.ctl.metas.load(Ordering::Relaxed);
    a.e.own_sync_surface("saves");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m1 + 1);
    wait(10_000).await;
    a.e.own_sync_surface("saves");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m1 + 1, "inside the 30 s gap: no probe");
    wait(25_000).await;
    a.e.own_sync_surface("saves");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m1 + 2, "past the gap: a probe");
    // An unknown surface is ignored; so is a signed-out engine.
    a.e.own_sync_surface("nonsense");
    wait(500).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), m1 + 2);
}

#[tokio::test(start_paused = true)]
async fn sign_out_cancels_pending_timers_and_the_poll() {
    let (server, a, _b) = two();
    servers(&a.e, &["s1", "s2"]);
    a.wire();
    a.e.own_sync_set_foreground(true);
    a.net.ctl.fail_uploads.store(5, Ordering::SeqCst);
    a.e.rail_move_by("srv:s2", -1).unwrap();
    wait(3_500).await; // failed; a retry is armed
    a.e.own_sync.reset(); // sign-out / account switch
    let metas = a.net.ctl.metas.load(Ordering::Relaxed);
    wait(POLL_MS * 3).await;
    assert_eq!(a.net.ctl.metas.load(Ordering::Relaxed), metas, "no retry and no poll for the previous account");
    assert_eq!(uploads(&server), 0);
}

#[tokio::test(start_paused = true)]
async fn sync_now_during_a_run_waits_for_it_instead_of_reporting_done_early() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2"]); }
    a.wire();
    a.net.ctl.block_next_upload.store(true, Ordering::SeqCst);
    a.e.rail_move_by("srv:s2", -1).unwrap();
    wait(3_500).await;
    a.net.ctl.entered.notified().await; // the timer's publish is parked in the server
    let e = a.e.clone();
    let now_task = tokio::spawn(async move { e.run_own_slot(OwnSlot::Rail, true).await });
    wait(1_000).await;
    assert!(!now_task.is_finished(), "a forced run must wait for the one in flight");
    a.net.ctl.release.notify_one();
    now_task.await.unwrap();
    assert!(uploads(&server) >= 1);
    b.sync(OwnSlot::Rail).await;
    assert_eq!(rail_order(&b.e), vec!["s2", "s1"]);
}

/// An edit that never got published (the process died inside the debounce) must still reach the
/// other devices: desktop keeps its dirty flag in memory only and recovers through the anti-entropy
/// check on the next start (the slot is "behind" local state). Every slot, with and without a
/// previously published snapshot, must do the same on native.
async fn kill_restart_publishes(slot: OwnSlot, edit: impl Fn(&Dev), seen: impl Fn(&Dev) -> String, prepublished: bool) {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2", "s3"]); }
    if prepublished {
        // A published once (its view now exists), B pulled it.
        a.e.rail_move_by("srv:s3", -1).unwrap();
        a.e.set_note("seed", "seed").unwrap();
        a.e.ach_note_message_at(None, 1_794_000_000_000);
        a.e.add_my_emoji("seed", &png(9)).unwrap();
        a.e.add_saved_gif_file(&gif(9), None).unwrap();
        put_message(&a.e, "conv-0", "m0");
        a.e.set_pinned("m0", true).unwrap();
        a.sync_all().await;
        b.sync_all().await;
    }
    let before = seen(&b);
    edit(&a);
    // (Achievement counter bumps are deliberately not "dirty" more than once per COUNTER_SYNC_MS:
    // they ride on anti-entropy, which is exactly the path under test.)
    assert!(a.dirty(slot) || slot == OwnSlot::Achievements, "{slot:?} marked dirty");
    uploads_reset(&server);
    // Kill: the in-memory scheduler state is gone; the database and the view persist.
    a.e.own_sync.reset();
    assert!(!a.dirty(slot));
    // Start: the connect pull (`spawn_own_sync` → `run_own_slot(slot, false)`).
    a.e.run_own_slot_with(slot, false, &a.net).await;
    assert_eq!(uploads(&server), 1, "{slot:?}: the unpublished edit was republished on start (prepublished={prepublished})");
    b.sync(slot).await;
    assert_ne!(seen(&b), before, "{slot:?}: the other device received the edit");
}

fn uploads_reset(server: &Server) {
    *server.uploads.lock().unwrap() = 0;
}

fn kill_cases() -> Vec<(OwnSlot, Box<dyn Fn(&Dev)>, Box<dyn Fn(&Dev) -> String>)> {
    vec![
        (OwnSlot::Rail, Box::new(|d: &Dev| d.e.rail_move_by("srv:s2", -1).unwrap()), Box::new(|d: &Dev| rail_order(&d.e).join(","))),
        (OwnSlot::Notes, Box::new(|d: &Dev| { d.e.set_note("u1", "after the kill").unwrap(); }), Box::new(|d: &Dev| d.e.note("u1"))),
        (OwnSlot::Emojis, Box::new(|d: &Dev| { d.e.add_my_emoji("fresh", &png(1)).unwrap(); }), Box::new(|d: &Dev| d.e.my_emojis().iter().map(|e| e.name.clone()).collect::<Vec<_>>().join(","))),
        (OwnSlot::Gifs, Box::new(|d: &Dev| { d.e.add_saved_gif_file(&gif(1), None).unwrap(); }), Box::new(|d: &Dev| d.e.saved_gif_files().len().to_string())),
        (OwnSlot::Saves, Box::new(|d: &Dev| { put_message(&d.e, "conv-1", "m1"); d.e.set_pinned("m1", true).unwrap(); }), Box::new(|d: &Dev| d.e.with_store(|s| repo::pinned_ids(s.conn(), "conv-1")).unwrap().join(","))),
        (OwnSlot::Achievements, Box::new(|d: &Dev| { for i in 0..4 { d.e.ach_note_message_at(None, 1_794_000_100_000 + i); } }), Box::new(|d: &Dev| msgs_total(d).to_string())),
    ]
}

#[tokio::test]
async fn an_unpublished_edit_survives_a_process_kill_for_every_slot_with_a_prior_snapshot() {
    for (slot, edit, seen) in kill_cases() {
        kill_restart_publishes(slot, &*edit, &*seen, true).await;
    }
}

#[tokio::test]
async fn an_unpublished_edit_survives_a_process_kill_for_every_slot_on_a_slot_never_written() {
    for (slot, edit, seen) in kill_cases() {
        kill_restart_publishes(slot, &*edit, &*seen, false).await;
    }
}

// The rail edit and the adopt of a remote layout are each one transaction: a reader (the UI, the
// publisher) can never observe the REMOTE layout carrying a LOCAL stamp or the reverse.
#[test]
fn a_rail_edit_and_an_adopt_never_interleave_their_layout_and_stamp() {
    rail_interleave(50);
}

#[test]
fn a_rail_edit_and_a_far_future_adopt_never_interleave_their_layout_and_stamp() {
    rail_interleave(3_600_000);
}

fn rail_interleave(ahead_ms: i64) {
    let server = Arc::new(Server::default());
    let a = Arc::new(device(&server, "me", "dev-a", true));
    servers(&a.e, &["s1", "s2"]);
    let remote_ts = cl_net::api::now_ms() + ahead_ms;
    let far_ahead = ahead_ms >= 3_600_000;
    let remote_layout = crate::rail::serialize(&crate::rail::parse_str(r#"{"v":2,"items":["s2","s1"]}"#));
    let remote = own_rail::RailSnap { updated_at: remote_ts, layout: remote_layout.clone() };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let reader = {
        let (a, stop) = (a.clone(), stop.clone());
        std::thread::spawn(move || {
            let mut bad = 0;
            while !stop.load(Ordering::Relaxed) {
                let s = a.e.rail_snap();
                // The remote layout carries the remote stamp, and only it does.
                // "Remote layout without the remote stamp" is always torn. "Remote stamp on a local layout" is only checkable
                // when the remote stamp is far enough ahead that no local edit (stamped with the wall clock, which a loaded
                // machine can carry past a near-future `remote_ts`) can legitimately carry it.
                let torn = (s.layout == remote_layout && s.updated_at != remote_ts) || (far_ahead && s.layout != remote_layout && s.updated_at == remote_ts);
                if torn && s.updated_at != 0 && s.updated_at != 1 {
                    bad += 1;
                    if bad <= 3 { eprintln!("torn pair: stamp {} (remote {remote_ts}) layout {}", s.updated_at, s.layout); }
                }
            }
            bad
        })
    };
    let adopter = {
        let (a, remote) = (a.clone(), remote.clone());
        std::thread::spawn(move || { for _ in 0..300 { let _ = a.e.rail_adopt_remote(&remote); } })
    };
    for i in 0..300 {
        let l = if i % 2 == 0 { r#"{"v":2,"items":["s1","s2"]}"# } else { r#"{"v":2,"items":[{"id":"fx","name":"F","color":null,"servers":["s1","s2"]}]}"# };
        a.e.rail_save_local(&crate::rail::serialize(&crate::rail::parse_str(l))).unwrap();
    }
    adopter.join().unwrap();
    stop.store(true, Ordering::Relaxed);
    assert_eq!(reader.join().unwrap(), 0, "a reader never saw a torn layout/stamp pair");
    // The newest write wins: a local edit stamped after the remote's keeps its layout.
    let s = a.e.rail_snap();
    assert!(s.updated_at > 1);
}

// An edit into My Emojis / saved GIFs and an adopt into them serialise: neither clobbers the other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_emoji_edit_racing_an_adopt_loses_nothing() {
    let (_server, a, b) = two();
    b.e.add_my_emoji("theirs", &png(2)).unwrap();
    b.sync(OwnSlot::Emojis).await;
    let a = Arc::new(a);
    let adopt = {
        let a = a.clone();
        tokio::spawn(async move { a.sync(OwnSlot::Emojis).await })
    };
    for i in 0..8u8 {
        a.e.add_my_emoji(&format!("mine{i}"), &png(10 + i)).unwrap();
    }
    adopt.await.unwrap();
    a.sync(OwnSlot::Emojis).await;
    let names: BTreeSet<String> = a.e.my_emojis().into_iter().map(|e| e.name).collect();
    for want in ["theirs", "mine0", "mine7"] {
        assert!(names.contains(want), "{want} survived: {names:?}");
    }
}

// The lost wake-up: a platform (uniffi) call is not inside Tokio, so `Handle::try_current()` failed
// and the debounce timer for the edit was never armed — the edit sat dirty until the next
// connect/foreground. With the host's runtime handed to the engine the timer is armed anywhere.
#[tokio::test(start_paused = true)]
async fn an_edit_from_a_thread_outside_the_runtime_still_arms_its_debounce() {
    let (server, a, b) = two();
    for d in [&a, &b] { servers(&d.e, &["s1", "s2", "s3"]); }
    a.wire();
    let a = Arc::new(a);

    // Control: no runtime handle given and an edit from a plain thread (what the UI thread is):
    // the edit is recorded but nothing is scheduled to publish it.
    {
        let a = a.clone();
        std::thread::spawn(move || a.e.rail_move_by("srv:s3", -1).unwrap()).join().unwrap();
    }
    wait(60_000).await;
    assert_eq!((uploads(&server), a.dirty(OwnSlot::Rail)), (0, true), "control: without the handle the wake-up is lost");

    // With the handle (cl-ffi gives it at open) the same kind of edit is published on its own.
    a.e.set_runtime_handle(tokio::runtime::Handle::current());
    {
        let a = a.clone();
        std::thread::spawn(move || a.e.rail_move_by("srv:s3", -1).unwrap()).join().unwrap();
    }
    wait(3_500).await;
    assert_eq!((uploads(&server), a.dirty(OwnSlot::Rail)), (1, false));
    b.sync(OwnSlot::Rail).await;
    assert_eq!(rail_order(&b.e), vec!["s3", "s1", "s2"]);
}

// ── App themes (`themes`, CLTHM1) ──────────────────────────────────────────────────────────

fn ocean() -> crate::app_theme::CustomThemeDef {
    crate::app_theme::presets().into_iter().find(|p| p.key == "ocean").unwrap().def
}

#[tokio::test]
async fn custom_themes_sync_create_edit_delete_and_the_server_never_sees_a_colour_or_a_name() {
    use crate::app_theme::library::ActiveTheme;
    use crate::own_sync::themes::ResolvedChoice;
    let (server, a, b) = two();
    let t = a.e.theme_create(&ocean()).unwrap();
    assert!(a.e.theme_choose_custom(&t.id));
    a.sync(OwnSlot::Themes).await;
    b.sync(OwnSlot::Themes).await;
    let on_b = b.e.theme_library();
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0].def, t.def);
    let blob = slot_bytes(&server, "me", "themes");
    assert!(!blob.is_empty() && !contains(&blob, "Ocean") && !contains(&blob, "#38bdf8"));
    // Which theme a device USES never syncs.
    assert_eq!(b.e.active_theme_choice(), None);
    assert_eq!(b.e.active_theme_resolved(), ResolvedChoice::Builtin("dark".into()));

    // B edits the colours: A's theme in use follows (same id, new colours).
    let mut edited = t.def.clone();
    edited.colors[5] = "#ff8800".into();
    edited.name = "Ocean at dusk".into();
    b.e.theme_update(&t.id, &edited).unwrap();
    b.sync(OwnSlot::Themes).await;
    a.sync(OwnSlot::Themes).await;
    match a.e.active_theme_resolved() { ResolvedChoice::Custom { id, def } => { assert_eq!(id, t.id); assert_eq!(def.name, "Ocean at dusk"); assert_eq!(def.colors[5], "#ff8800"); } r => panic!("{r:?}") }

    // B deletes it: the tombstone wins on A, and A KEEPS showing its own copy (never switched by sync).
    b.e.theme_remove(&t.id).unwrap();
    b.sync(OwnSlot::Themes).await;
    a.sync(OwnSlot::Themes).await;
    assert!(a.e.theme_library().is_empty());
    assert!(matches!(a.e.active_theme_resolved(), ResolvedChoice::Custom { .. }), "a remote delete never switches this device's theme");

    // Deleting the theme in use HERE goes back to its base.
    let t2 = a.e.theme_create(&ocean()).unwrap();
    assert!(a.e.theme_choose_custom(&t2.id));
    a.e.theme_remove(&t2.id).unwrap();
    assert_eq!(a.e.active_theme_choice(), Some(ActiveTheme::Builtin("dark".into())));
}

#[tokio::test]
async fn the_theme_library_caps_at_24_names_unique_and_refuses_junk() {
    let (_server, a, _b) = two();
    for i in 0..24 { let r = a.e.theme_create(&ocean()); assert!(r.is_ok(), "#{i}"); }
    let names: Vec<String> = a.e.theme_library().iter().map(|t| t.def.name.clone()).collect();
    assert_eq!(names[0], "Ocean");
    assert_eq!(names[1], "Ocean 2");
    assert_eq!(a.e.theme_create(&ocean()).unwrap_err(), crate::own_sync::themes::LibraryRefusal::Full);
    let first = a.e.theme_library()[0].id.clone();
    assert_eq!(a.e.theme_duplicate(&first).unwrap_err(), crate::own_sync::themes::LibraryRefusal::Full);
    a.e.theme_remove(&first).unwrap();
    assert_eq!(a.e.theme_duplicate(&a.e.theme_library()[0].id).unwrap().def.name, "Ocean 2 copy");
    assert!(!a.e.theme_choose_builtin("neon"));
    assert!(a.e.theme_choose_builtin("system"));
    assert!(!a.e.theme_choose_custom("nope"));
}

#[test]
fn themes_ride_in_backup_kv_and_a_restore_brings_the_applied_theme_back() {
    let server = Arc::new(Server::default());
    let a = device(&server, "me", "dev-a", true);
    let t = a.e.theme_create(&ocean()).unwrap();
    assert!(a.e.theme_choose_custom(&t.id));
    let kv = a.e.with_read(|s| -> cl_store::Result<serde_json::Map<String, Value>> { Ok(crate::own_sync::themes::export_kv(s.conn())) }).unwrap();
    assert!(kv.contains_key("cipherline_custom_themes_{uid}") && kv.contains_key("cipherline_custom_themes_meta_{uid}") && kv.contains_key("cipherline_active_theme_{uid}"));
    let b = device(&server, "me", "dev-b", true);
    let (lib, active) = b.e.with_store(|s| crate::own_sync::themes::import_kv(s.conn(), &kv, 1_800_000_000_000));
    assert!(lib && active);
    assert_eq!(b.e.theme_library()[0].def, t.def);
    assert!(matches!(b.e.active_theme_resolved(), crate::own_sync::themes::ResolvedChoice::Custom { ref id, .. } if *id == t.id));
    // A hostile carried mirror is ignored.
    let mut bad = serde_json::Map::new();
    bad.insert("cipherline_active_theme_{uid}".into(), Value::String("{\"kind\":\"builtin\",\"id\":\"<script>\"}".into()));
    assert_eq!(b.e.with_store(|s| crate::own_sync::themes::import_kv(s.conn(), &bad, 1)), (false, false));
}


// ── My stickers (own_sync::stickers) and stickers inside messages (crate::stickers) ───────────────

/// A valid PNG-magic image of `kb` KiB, distinct per `n`.
fn big_png(n: u8, kb: usize) -> Vec<u8> {
    let mut v = png(n);
    v.resize(kb * 1024, n);
    v
}

#[tokio::test]
async fn my_stickers_sync_with_a_512_kib_cap_and_stay_apart_from_my_emojis() {
    let (server, a, b) = two();
    let wave = a.e.add_my_sticker("wave", &big_png(1, 400)).unwrap();
    assert!(a.e.add_my_emoji("wave", &big_png(1, 400)).is_err(), "400 KiB is too big for an emoji and fine for a sticker");
    assert!(a.e.my_emojis().is_empty(), "the libraries never mix");
    assert!(a.e.add_my_sticker("huge", &big_png(2, 513)).is_err(), "over 512 KiB");
    assert!(a.e.add_my_sticker("bad name", &png(3)).is_err());
    assert!(a.e.add_my_sticker("svg", b"<svg onload=alert(1)/>").is_err());
    assert_eq!(a.e.add_my_sticker("again", &big_png(1, 400)).unwrap().id, wave.id, "same bytes, same sticker");
    let star = a.e.add_my_sticker("star", &png(4)).unwrap();

    a.sync(OwnSlot::Stickers).await;
    b.sync(OwnSlot::Stickers).await;
    assert_eq!(b.e.my_stickers().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["wave", "star"]);
    assert_eq!(b.e.my_sticker_bytes(&wave.id).unwrap().0.len(), 400 * 1024);
    let blob = slot_bytes(&server, "me", "personal_stickers");
    assert!(blob.starts_with(b"CLSTK1") && !contains(&blob, "wave") && !contains(&blob, "pretend-png"), "the server sees an opaque CLSTK1 container");
    assert!(slot_bytes(&server, "me", "personal_emojis").is_empty(), "an emoji slot nobody wrote");
    for p in all_files_under(&b.dir) { assert!(!contains(&std::fs::read(p).unwrap(), "pretend-png"), "sealed on disk"); }

    b.e.rename_my_sticker(&star.id, "shiny").unwrap();
    b.e.move_my_sticker(&star.id, 0).unwrap();
    b.sync(OwnSlot::Stickers).await;
    a.sync(OwnSlot::Stickers).await;
    assert_eq!(a.e.my_stickers().iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), vec!["shiny", "wave"]);
    a.e.remove_my_sticker(&wave.id).unwrap();
    a.sync(OwnSlot::Stickers).await;
    b.sync(OwnSlot::Stickers).await;
    assert_eq!(b.e.my_stickers().len(), 1);
    assert!(b.e.my_sticker_bytes(&wave.id).is_err());
    assert_eq!(all_files_under(&b.dir.join("own").join("stickers")).len(), 1);
}

#[tokio::test]
async fn a_sticker_whose_bytes_do_not_hash_to_its_id_is_never_stored() {
    let (server, a, b) = two();
    let s = a.e.add_my_sticker("good", &png(5)).unwrap();
    a.sync(OwnSlot::Stickers).await;
    let mut payload = open_blob(&b, &slot_bytes(&server, "me", "personal_stickers"), "CLSTK1", "personal_stickers").await;
    payload["files"][&s.id] = cl_crypto::encoding::b64(&png(6)).into();
    let applied = <stickers::Stickers as SlotKind>::apply(&b.e, stickers::decode_payload(&payload.to_string()).unwrap()).unwrap();
    assert!(!applied.changed);
    assert!(b.e.my_stickers().is_empty());
}

#[tokio::test]
async fn stickers_ride_in_messages_and_land_in_the_received_cache() {
    let (_server, a, b) = two();
    let wave = a.e.add_my_sticker("wave", &big_png(7, 300)).unwrap();
    // Send: the row and the outbox hold NO bytes; the wire adds them at the last moment.
    let id = a.e.send_sticker("c", "personal", &wave.id, None, "wave", Some("orig-1")).await.unwrap();
    let row = a.e.with_store(|s| cl_store::repo::message(s.conn(), &id)).unwrap().unwrap();
    assert_eq!(row.kind, "text", "a sticker is a text message: an older client shows the fallback");
    assert_eq!(row.body_text.as_deref(), Some("[Sticker: wave]"));
    assert!(!row.content_json.contains("bytes_b64"), "history never holds the bytes");
    let queued: Vec<String> = a.e.with_store(|s| cl_store::repo::outbox_due(s.conn(), i64::MAX)).unwrap().into_iter().map(|o| o.content_json).collect();
    assert_eq!(queued.len(), 1);
    assert!(!queued[0].contains("bytes_b64"));
    let wire_json = a.e.attach_stickers(&queued[0]);
    let wire: Value = serde_json::from_str(&wire_json).unwrap();
    assert_eq!(wire["sticker"]["source"], "personal");
    assert_eq!(wire["reply_to_id"], "orig-1");
    assert!(wire["sticker"]["bytes_b64"].as_str().unwrap().len() > 400_000);
    assert_eq!(a.e.attach_stickers(&wire_json), wire_json, "idempotent");
    assert_eq!(a.e.recent_stickers().len(), 1);
    // The franking commitment covers the text PLUS the sticker token (desktop stickerReportText).
    let body = cl_crypto::franking::frank_body(&wire).unwrap().1;
    assert_eq!(body, format!("[Sticker: wave]\n<:wave:{}>", wave.id));

    // Receive on B: validated, stripped, cached, renderable; never joins My stickers.
    assert!(b.e.personal_sticker_image(&wave.id).is_none());
    let mut got = wire.clone();
    assert!(b.e.take_sticker(&mut got));
    assert!(got["sticker"].get("bytes_b64").is_none() && got["sticker"]["id"] == wave.id.as_str());
    assert_eq!(b.e.personal_sticker_image(&wave.id).unwrap().0.len(), 300 * 1024);
    assert!(b.e.my_stickers().is_empty());
    assert_eq!(crate::stickers::preview_text(&got.to_string()).as_deref(), Some("Sticker: wave"));
    // "Add to My stickers" from the cache; again says already.
    let (saved, msg) = b.e.save_to_my_stickers("personal", &wave.id, None, "wave").await;
    assert!(saved, "{msg}");
    assert_eq!(b.e.my_stickers().len(), 1);
    assert!(!b.e.save_to_my_stickers("personal", &wave.id, None, "wave").await.0);

    // Forged: hash mismatch, wrong magic, oversize, a server sticker carrying bytes, wrong type: the sticker is dropped (fallback text only).
    let ok_b64 = cl_crypto::encoding::b64(&png(9));
    for bad in [
        json!({"source":"personal","id": cl_crate_id(&png(8)),"name":"evil","mime":"image/png","animated":false,"bytes_b64": ok_b64}),
        json!({"source":"personal","id": cl_crate_id(b"GIF7 nope"),"name":"evil","mime":"image/png","animated":false,"bytes_b64": cl_crypto::encoding::b64(b"GIF7 nope")}),
        json!({"source":"personal","id": cl_crate_id(&big_png(9, 513)),"name":"evil","mime":"image/png","animated":false,"bytes_b64": cl_crypto::encoding::b64(&big_png(9, 513))}),
        json!({"source":"server","id":"0b8f3c1e-1111-4222-8333-444455556666","server_id":"0b8f3c1e-1111-4222-8333-444455556667","name":"evil","bytes_b64": ok_b64}),
        json!({"source":"personal","id": cl_crate_id(&png(9)),"name":"Bad Name","mime":"image/png","bytes_b64": ok_b64}),
    ] {
        let mut c = json!({"type":"text","text":"[Sticker: evil]","sticker": bad});
        assert!(b.e.take_sticker(&mut c));
        assert!(c.get("sticker").is_none(), "{c}");
    }
    assert!(b.e.personal_sticker_image(&cl_crate_id(&png(9))).is_none() && b.e.personal_sticker_image(&cl_crate_id(&png(8))).is_none());
    let mut not_text = json!({"type":"attachment","sticker": {"source":"personal","id": cl_crate_id(&png(9)),"name":"x_y","mime":"image/png","bytes_b64": ok_b64}});
    assert!(b.e.take_sticker(&mut not_text) && not_text.get("sticker").is_none(), "only a text message may carry a sticker");
    // A personal sticker whose bytes are not on this device goes out as the fallback text only.
    let gone = json!({"type":"text","text":"[Sticker: ghost]","sticker":{"source":"personal","id": cl_crate_id(&png(11)),"name":"ghost","mime":"image/png","animated":false}}).to_string();
    let w: Value = serde_json::from_str(&b.e.attach_stickers(&gone)).unwrap();
    assert!(w.get("sticker").is_none() && w["text"] == "[Sticker: ghost]");
}

// ── mutes (docs/specs/mute-sync.md): the whole protocol against the in-memory server ───────

mod mutes_tests {
    use super::*;
    use crate::timed_mute::MuteDuration;
    use crate::own_sync::mutes::Mutes;
    use crate::own_sync::SlotKind;

    const CH: &str = "11111111-1111-4111-8111-111111111111";
    const DM: &str = "22222222-2222-4222-8222-222222222222";
    const SRV: &str = "33333333-3333-4333-8333-333333333333";

    fn live(d: &Dev) -> Vec<String> { d.e.mutes().keys().cloned().collect() }

    fn conv_with_unread(e: &Engine, id: &str, kind: &str) {
        let at = cl_crypto::time::to_iso(cl_net::api::now_ms() - 60_000);
        e.with_store(|s| repo::upsert_conversation(s.conn(), &repo::Conversation { id: id.into(), kind: kind.into(), title: Some("Sage".into()), other_user_id: Some("u2".into()), created_at: at, last_order_at: None, hidden_at: None })).unwrap();
        let m = cl_crypto::time::to_iso(cl_net::api::now_ms() - 2_000);
        e.with_store(|s| repo::insert_message(s.conn(), &Message {
            id: "m1".into(), conversation_id: id.into(), author_user_id: Some("u2".into()), author_device_id: Some("d".into()), kind: "text".into(), content_json: "{}".into(),
            body_text: Some("hello".into()), sent_at: m.clone(), order_at: m, status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }).unwrap());
    }

    #[tokio::test]
    async fn a_mute_set_on_one_device_reaches_the_other_and_never_echoes_back() {
        let (server, a, b) = two();
        a.e.mute_set(CH, MuteDuration::Forever).unwrap();
        a.e.mute_set(DM, MuteDuration::Hour8).unwrap();     // a DM / group conversation id: same record
        a.e.mute_set(SRV, MuteDuration::Hour1).unwrap();
        a.sync(OwnSlot::Mutes).await;
        let blob = slot_bytes(&server, "me", "mutes");
        assert!(blob.starts_with(b"CLMUT1"), "6-byte magic");
        assert!(!contains(&blob, CH) && !contains(&blob, DM) && !contains(&blob, "until"), "the server can read no id and no duration");
        b.sync(OwnSlot::Mutes).await;
        assert_eq!(live(&b), live(&a));
        assert_eq!(live(&b).len(), 3);
        let uploads = *server.uploads.lock().unwrap();
        b.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;
        assert_eq!(*server.uploads.lock().unwrap(), uploads, "adopting is not a local change: no echo");
    }

    #[tokio::test]
    async fn an_unmute_is_carried_back_as_a_tombstone_and_an_old_copy_cannot_revive_it() {
        let (_server, a, b) = two();
        a.e.mute_set(DM, MuteDuration::Forever).unwrap();
        a.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;
        assert_eq!(live(&b), vec![DM.to_string()]);
        b.e.unmute(DM).unwrap();
        b.sync(OwnSlot::Mutes).await;
        a.sync(OwnSlot::Mutes).await;
        assert!(live(&a).is_empty(), "the unmute reached the device that set the mute");
        // A republishes (anti-entropy / next edit): the mute does not come back on B.
        a.e.mute_set(CH, MuteDuration::Forever).unwrap();
        a.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;
        assert_eq!(live(&b), vec![CH.to_string()]);
    }

    #[tokio::test]
    async fn concurrent_edits_of_one_id_converge_to_the_same_winner() {
        let (_server, a, b) = two();
        a.e.mute_set(CH, MuteDuration::Hour1).unwrap();
        a.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;
        // Both edit while apart: A unmutes, then B (later) re-mutes for 8 h.
        a.e.unmute(CH).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        b.e.mute_set(CH, MuteDuration::Hour8).unwrap();
        a.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;
        a.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;
        assert_eq!(live(&a), vec![CH.to_string()]);
        assert_eq!(a.e.mute_record(), b.e.mute_record(), "identical records on both devices");
    }

    #[tokio::test]
    async fn an_offline_device_catches_up_from_the_slot_alone() {
        let (_server, a, b) = two();
        a.e.mute_set(CH, MuteDuration::Forever).unwrap();
        a.sync(OwnSlot::Mutes).await;
        a.e.mute_set(SRV, MuteDuration::Hour8).unwrap();
        a.e.unmute(CH).unwrap();
        a.sync(OwnSlot::Mutes).await;
        b.sync(OwnSlot::Mutes).await;      // first contact: never saw the intermediate states
        assert_eq!(live(&b), vec![SRV.to_string()]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_nudge_pulls_within_a_second_and_a_burst_of_nudges_is_one_run() {
        let (server, a, b) = two();
        a.wire();
        b.wire();
        a.e.mute_set(DM, MuteDuration::Forever).unwrap();      // arms A's 3 s debounce
        wait(3_500).await;                                      // A publishes (the server would now send own_slot:changed to B)
        assert_eq!(uploads(&server), 1);
        let metas = b.net.ctl.metas.load(Ordering::Relaxed);
        for _ in 0..5 { b.e.own_sync_on_nudge("mutes"); }      // a burst of frames
        // The runs do real blocking work (decrypt, store) under a paused clock: give them real time, bounded by VIRTUAL time (< 1.5 s).
        let mut waited = 0u64;
        while live(&b).is_empty() && waited < 1_500 { wait(10).await; waited += 10; std::thread::sleep(std::time::Duration::from_millis(5)); }
        assert_eq!(live(&b), vec![DM.to_string()], "B has the mute within about a second of the nudge, with no poll and no focus");
        wait(1_200).await;                                      // let the burst's trailing run finish too
        assert!(b.net.ctl.metas.load(Ordering::Relaxed) - metas <= 2, "a burst of nudges is one (or one trailing) probe, not five");
        // A slot this build does not know is ignored.
        let m = b.net.ctl.metas.load(Ordering::Relaxed);
        b.e.own_sync_on_nudge("history");
        b.e.own_sync_on_nudge("../../etc");
        wait(2_000).await;
        assert_eq!(b.net.ctl.metas.load(Ordering::Relaxed), m);
    }

    #[tokio::test]
    async fn a_hostile_or_newer_format_snapshot_changes_nothing() {
        let (_server, a, b) = two();
        b.e.mute_set(CH, MuteDuration::Forever).unwrap();
        let before = b.e.mute_record();
        for payload in [r#"{"v":3,"mutes":{}}"#.to_string(), "{nope".to_string(), "x".repeat(300 * 1024)] {
            assert!(Mutes::decode(&payload).is_err());
        }
        // The slot bytes themselves are junk: the engine keeps its record.
        a.e.mute_set(DM, MuteDuration::Forever).unwrap();
        b.sync(OwnSlot::Mutes).await;
        assert!(b.e.mute_record().mutes.contains_key(CH));
        assert_eq!(before.mutes.get(CH), b.e.mute_record().mutes.get(CH));
    }

    #[tokio::test]
    async fn a_single_device_account_uploads_nothing_for_mutes() {
        let server = Arc::new(Server::default());
        let a = device(&server, "me", "dev-a", true);
        a.e.mute_set(CH, MuteDuration::Forever).unwrap();
        a.sync(OwnSlot::Mutes).await;
        assert_eq!(uploads(&server), 0);
        assert_eq!(*server.prekey_bundle_calls.lock().unwrap(), 0, "no prekey spent");
        assert_eq!(live(&a), vec![CH.to_string()], "local mute untouched");
    }

    /// The closed-app guarantee: a mute set on another device is in the store before the wake pass decides.
    #[tokio::test]
    async fn the_wake_pass_honours_a_mute_set_on_another_device_and_an_unmute_restores_the_ring() {
        let (_server, a, b) = two();
        conv_with_unread(&b.e, DM, "dm");
        b.wire();
        // Nothing muted yet: the DM would ring.
        assert_eq!(b.e.take_notifications().iter().filter(|n| n.conversation_id == DM).count(), 1);
        // New message arrives; meanwhile desktop (A) muted the conversation.
        let m2 = cl_crypto::time::to_iso(cl_net::api::now_ms() - 1_000);
        b.e.with_store(|s| repo::insert_message(s.conn(), &Message {
            id: "m2".into(), conversation_id: DM.into(), author_user_id: Some("u2".into()), author_device_id: Some("d".into()), kind: "text".into(), content_json: "{}".into(),
            body_text: Some("again".into()), sent_at: m2.clone(), order_at: m2, status: "received".into(), edited_at: None, deleted: false, placeholder: false, saved: false, reply_to_id: None,
        }).unwrap());
        a.e.mute_set(DM, MuteDuration::Hour8).unwrap();
        a.sync(OwnSlot::Mutes).await;
        let _ = b.e.on_wake().await;     // the pass fails its HTTP reads (nothing listens) but its mutes probe goes through the fake server
        assert!(b.e.take_notifications().iter().all(|n| n.conversation_id != DM), "muted elsewhere a moment ago: this phone stays silent");
        assert_eq!(b.e.chat_notif_mode(DM), crate::server_ext::NotifMode::None);
        // Unmuted elsewhere: the next wake restores the saved level.
        a.e.unmute(DM).unwrap();
        a.sync(OwnSlot::Mutes).await;
        let _ = b.e.on_wake().await;
        assert_eq!(b.e.chat_notif_mode(DM), crate::server_ext::NotifMode::All);
    }

    #[test]
    fn dm_and_group_mute_follow_the_channel_rules_and_the_saved_level_survives() {
        let (_server, a, _b) = two();
        a.e.set_chat_notif_mode(DM, crate::server_ext::NotifMode::Mentions).unwrap();
        assert_eq!(a.e.chat_notif_mode(DM), crate::server_ext::NotifMode::Mentions);
        a.e.mute_set(DM, MuteDuration::Min15).unwrap();
        assert_eq!(a.e.chat_notif_mode(DM), crate::server_ext::NotifMode::None, "a live mute reads as Off");
        assert_eq!(a.e.chat_saved_notif_mode(DM), crate::server_ext::NotifMode::Mentions, "the saved level stays underneath");
        a.e.unmute(DM).unwrap();
        assert_eq!(a.e.chat_notif_mode(DM), crate::server_ext::NotifMode::Mentions, "unmute restores it");
        // Picking a level while muted ends the mute (newest intent).
        a.e.mute_set(DM, MuteDuration::Forever).unwrap();
        a.e.set_chat_notif_mode(DM, crate::server_ext::NotifMode::All).unwrap();
        assert_eq!(a.e.chat_notif_mode(DM), crate::server_ext::NotifMode::All);
        assert!(a.e.mute_state(DM).is_none());
        // The old UI's permanent "Mute" is the shared mute now.
        a.e.set_chat_notif_mode(DM, crate::server_ext::NotifMode::None).unwrap();
        assert_eq!(a.e.mute_state(DM), Some(None));
    }

    #[test]
    fn a_legacy_permanent_chat_mute_migrates_once_and_skips_an_id_another_device_unmuted() {
        let (_server, a, _b) = two();
        a.e.set_setting(&format!("notif.chat.{DM}"), Some("none")).unwrap();
        a.e.set_setting(&format!("notif.chat.{CH}"), Some("none")).unwrap();
        // The record already holds a tombstone for CH (unmuted on another device before this one migrated).
        let t = cl_net::api::now_ms() - 1_000;
        a.e.set_setting(crate::timed_mute::SETTING, Some(&crate::mute_state::serialize(&crate::mute_state::MuteState { gone: [(CH.to_string(), t)].into(), ..Default::default() }))).unwrap();
        assert_eq!(a.e.mute_state(DM), Some(None), "migrated to until-I-turn-it-back-on");
        assert!(a.e.mute_state(CH).is_none(), "the tombstone is respected");
        assert_eq!(a.e.setting(&format!("notif.chat.{DM}")), None, "the legacy level is cleared");
        assert_eq!(a.e.setting(&format!("notif.chat.{CH}")), None);
    }

    #[test]
    fn a_backup_restore_merges_by_stamp_and_carries_an_unmute() {
        let (_server, a, _b) = two();
        a.e.mute_set(CH, MuteDuration::Forever).unwrap();
        let blob = a.e.mutes_backup_blob().unwrap();
        a.e.unmute(CH).unwrap();                                // newer than the backup
        a.e.merge_mutes_blob(&blob).unwrap();
        assert!(a.e.mute_state(CH).is_none(), "an older backup cannot undo a newer unmute");
        assert!(crate::timed_mute::parse(Some(&blob), cl_net::api::now_ms()).contains_key(CH), "and the blob is still a valid v1-readable record");
    }
}

// ── real-time nudge for EVERY slot this build syncs (own_slot:changed, docs/specs/mute-sync.md) ──
//
// Device A changes the slot's data and publishes; the server would now send `own_slot:changed {slot}` to B; B pulls on the nudge
// alone (no poll, no foreground) within a second, merges by the slot's own rule, tells the UI (`OwnDataChanged`), and does NOT
// echo (uploads unchanged). A burst of nudges is one run; unknown names and `history` are ignored.
mod nudge_tests {
    use super::*;

    async fn run_nudge(slot: OwnSlot, setup: impl Fn(&Dev), change: impl Fn(&Dev), seen: impl Fn(&Dev) -> bool) {
        let (server, a, b) = two();
        setup(&a);
        setup(&b);
        a.wire();
        b.wire();
        let mut rx = b.e.subscribe();
        change(&a);                                    // marks the slot dirty: A's 3 s debounce
        wait(4_500).await;
        assert!(uploads(&server) >= 1, "{}: A published", slot.name());
        assert!(!seen(&b), "{}: B has nothing before the nudge (control)", slot.name());
        let up = uploads(&server);
        let metas = b.net.ctl.metas.load(Ordering::Relaxed);
        for _ in 0..6 { b.e.own_sync_on_nudge(slot.name()); }          // a burst
        let mut waited = 0u64;
        while !seen(&b) && waited < 1_500 { wait(10).await; waited += 10; std::thread::sleep(std::time::Duration::from_millis(5)); }
        assert!(seen(&b), "{}: B has it within about a second of the nudge", slot.name());
        wait(1_500).await;
        assert!(b.net.ctl.metas.load(Ordering::Relaxed) - metas <= 3, "{}: a burst of six nudges is one run (plus one trailing), not six", slot.name());
        assert_eq!(uploads(&server), up, "{}: adopting is not a local change: no echo", slot.name());
        let mut saw_event = false;
        while let Ok(ev) = rx.try_recv() { if matches!(ev, EngineEvent::OwnDataChanged(ref s) if s == slot.name()) || matches!(ev, EngineEvent::ServersChanged) { saw_event = true; } }
        assert!(saw_event, "{}: the UI is told to re-read", slot.name());
    }

    #[tokio::test(start_paused = true)]
    async fn saves() {
        run_nudge(OwnSlot::Saves, |d| put_message(&d.e, "conv-1", "m1"), |a| { a.e.set_pinned("m1", true).unwrap(); },
            |b| !b.e.with_store(|s| repo::pinned_ids(s.conn(), "conv-1")).unwrap().is_empty()).await;
    }
    #[tokio::test(start_paused = true)]
    async fn gifs() {
        run_nudge(OwnSlot::Gifs, |_| {}, |a| { a.e.add_saved_gif_file(&gif(1), Some("cat.gif")).unwrap(); }, |b| b.e.saved_gif_files().len() == 1).await;
    }
    #[tokio::test(start_paused = true)]
    async fn emojis() {
        run_nudge(OwnSlot::Emojis, |_| {}, |a| { a.e.add_my_emoji("heart", &png(1)).unwrap(); }, |b| b.e.my_emojis().len() == 1).await;
    }
    #[tokio::test(start_paused = true)]
    async fn notes() {
        run_nudge(OwnSlot::Notes, |_| {}, |a| { a.e.set_note("friend-1", "hello").unwrap(); }, |b| b.e.note("friend-1") == "hello").await;
    }
    #[tokio::test(start_paused = true)]
    async fn achievements() {
        run_nudge(OwnSlot::Achievements, |_| {}, |a| { for i in 0..3 { a.e.ach_note_message_at(None, 1_794_000_000_000 + i); } }, |b| msgs_total(b) >= 3.0).await;
    }
    #[tokio::test(start_paused = true)]
    async fn rail() {
        run_nudge(OwnSlot::Rail, |d| servers(&d.e, &["s1", "s2", "s3"]), |a| { a.e.rail_move_by("srv:s3", -1).unwrap(); },
            |b| rail_order(&b.e) == vec!["s1", "s3", "s2"]).await;
    }
    #[tokio::test(start_paused = true)]
    async fn card_styles() {
        let lib = json!({ "v": 1, "items": [{ "id": "s1", "name": "Warm card", "style": { "v": 1, "text": "#ffefd2" } }] }).to_string();
        run_nudge(OwnSlot::CardStyles, |_| {}, |a| {
            a.e.with_store(|s| repo::meta_set(s.conn(), crate::card_style::LIBRARY_META, &lib)).unwrap();
            a.e.card_library_restored();
        }, |b| b.e.card_library().len() == 1).await;
    }
    #[tokio::test(start_paused = true)]
    async fn themes() {
        run_nudge(OwnSlot::Themes, |_| {}, |a| { a.e.theme_create(&ocean()).unwrap(); }, |b| b.e.theme_library().len() == 1).await;
    }
    #[tokio::test(start_paused = true)]
    async fn mutes() {
        run_nudge(OwnSlot::Mutes, |_| {}, |a| { a.e.mute_set("22222222-2222-4222-8222-222222222222", crate::timed_mute::MuteDuration::Forever).unwrap(); },
            |b| !b.e.mutes().is_empty()).await;
    }
    #[tokio::test(start_paused = true)]
    async fn stickers() {
        run_nudge(OwnSlot::Stickers, |_| {}, |a| { a.e.add_my_sticker("wave", &super::big_png(1, 4)).unwrap(); },
            |b| b.e.my_stickers().len() == 1).await;
    }

    #[test]
    fn unknown_names_and_history_resolve_to_no_slot_and_every_synced_slot_resolves() {
        for name in ["history", "", "../x", "nope", "THEMES"] { assert!(OwnSlot::from_name(name).is_none(), "{name}"); }
        for s in OwnSlot::ALL { assert_eq!(OwnSlot::from_name(s.name()), Some(s)); }
        assert_eq!(OwnSlot::ALL.len(), 10, "saves gifs emojis notes achievements rail card_styles themes mutes stickers");
    }

    #[tokio::test(start_paused = true)]
    async fn an_unknown_or_history_nudge_makes_no_request() {
        let (_server, _a, b) = two();
        b.wire();
        let m = b.net.ctl.metas.load(Ordering::Relaxed);
        for n in ["history", "bogus", "../../etc/passwd", ""] { b.e.own_sync_on_nudge(n); }
        wait(3_000).await;
        assert_eq!(b.net.ctl.metas.load(Ordering::Relaxed), m);
        assert_eq!(b.net.ctl.downloads.load(Ordering::Relaxed), 0);
    }
}

// ── a snapshot that cannot be downloaded is not retried on every trigger (report 9d57c1bb) ──────────

/// Delegates to a real `Net` except that the slot download always fails, counting the attempts.
struct BadDownload { inner: Arc<Net>, attempts: AtomicU32 }
impl Transport for BadDownload {
    async fn slot_meta(&self, s: &str) -> Result<Option<String>> { self.inner.slot_meta(s).await }
    async fn slot_download(&self, _: &str) -> Result<Option<Vec<u8>>> {
        self.attempts.fetch_add(1, Ordering::Relaxed);
        Err(SyncError::State("response is larger than allowed".into()))
    }
    async fn slot_upload(&self, s: &str, b: Vec<u8>) -> Result<()> { self.inner.slot_upload(s, b).await }
    async fn own_identities(&self) -> Result<Option<Vec<OwnIdentity>>> { self.inner.own_identities().await }
    async fn own_devices(&self) -> Result<Vec<RecipientDevice>> { self.inner.own_devices().await }
}

#[tokio::test(start_paused = true)]
async fn a_failing_snapshot_download_backs_off_instead_of_retrying_on_every_trigger() {
    let (_server, a, b) = two();
    a.e.set_note("u", "hello").unwrap();
    a.sync(OwnSlot::Notes).await;
    let bad = BadDownload { inner: b.net.clone(), attempts: AtomicU32::new(0) };
    let tries = || bad.attempts.load(Ordering::Relaxed);

    // Focus, poll ticks, nudges and picker opens are all non-forced runs of the same slot.
    for _ in 0..6 { b.e.run_own_slot_with(OwnSlot::Notes, false, &bad).await; }
    assert_eq!(tries(), 1, "six triggers in a row download the unreadable snapshot once");

    wait(61_000).await;
    b.e.run_own_slot_with(OwnSlot::Notes, false, &bad).await;
    assert_eq!(tries(), 2, "after the first wait it tries again");
    wait(61_000).await;
    b.e.run_own_slot_with(OwnSlot::Notes, false, &bad).await;
    assert_eq!(tries(), 2, "and the second wait is longer (2 min)");
    wait(60_000).await;
    b.e.run_own_slot_with(OwnSlot::Notes, false, &bad).await;
    assert_eq!(tries(), 3);

    // An explicit "sync now" always tries.
    b.e.run_own_slot_with(OwnSlot::Notes, true, &bad).await;
    assert_eq!(tries(), 4);

    // A newer revision (another device wrote the slot) is a new snapshot: no waiting.
    a.e.set_note("u", "newer").unwrap();
    a.sync(OwnSlot::Notes).await;
    b.e.run_own_slot_with(OwnSlot::Notes, false, &bad).await;
    assert_eq!(tries(), 5);

    // Once downloads work again the backed-off slot recovers on the next forced run and the delay is forgotten.
    b.sync(OwnSlot::Notes).await;
    assert_eq!(b.e.note("u"), "newer");
    assert_eq!(b.e.own_sync.pull_backoff.lock().unwrap()[OwnSlot::Notes as usize].streak, 0);
}
